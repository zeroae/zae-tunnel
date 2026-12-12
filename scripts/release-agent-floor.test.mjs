// The release's check of the construct's lowest agent version at an issuer outside the
// deployment (#389; spec #360, decision 44): it is the first release whose agent reads a
// broker's addresses at the standard path, and every later release keeps it. The check
// runs in the release's first job (.github/workflows/release.yml), before anything is
// built or published; here it runs against a stand-in of crates.io's index, on loopback.
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import { join } from "node:path";
import { after, before, test } from "node:test";
import { promisify } from "node:util";

import { firstReading, refusal } from "./ci/release-agent-floor.mjs";

const root = join(import.meta.dirname, "..");
const script = join(root, "scripts/ci/release-agent-floor.mjs");

// The construct's floor and the declared version, as this checkout has them.
const floor = /^const OUTSIDE_ISSUER_AGENT_VERSION = "(.+)";$/m.exec(
  readFileSync(join(root, "packages/zae-tunnel-cdk/src/broker.ts"), "utf8"),
)?.[1];
const declared = /^version = "(.+)"$/m.exec(
  readFileSync(join(root, "Cargo.toml"), "utf8"),
)?.[1];

test("the first release that reads the standard path is the lowest release after the newest that does not, a later one keeping it", () => {
  const newestWithout = "0.1.1";
  const earlier = ["0.1.0", "0.1.1"];
  // The release that brings it, before it is published, and once it is.
  assert.equal(
    firstReading({ newestWithout, released: earlier, declared: "0.2.0" }),
    "0.2.0",
  );
  assert.equal(
    firstReading({
      newestWithout,
      released: [...earlier, "0.2.0"],
      declared: "0.2.1",
    }),
    "0.2.0",
  );
  assert.equal(
    firstReading({
      newestWithout,
      released: [...earlier, "0.2.0", "0.2.1"],
      declared: "0.3.0",
    }),
    "0.2.0",
  );
  // A release cut under another number is the first, whatever the construct says.
  assert.equal(
    firstReading({ newestWithout, released: earlier, declared: "0.1.2" }),
    "0.1.2",
  );
  assert.equal(
    firstReading({ newestWithout, released: earlier, declared: "0.3.0" }),
    "0.3.0",
  );
  // A pre-release is no release: the construct takes none as a floor, so the release it
  // comes before is the first, published or not.
  assert.equal(
    firstReading({ newestWithout, released: earlier, declared: "0.2.0-rc.1" }),
    "0.2.0",
  );
  assert.equal(
    firstReading({
      newestWithout,
      released: [...earlier, "0.2.0-rc.1"],
      declared: "0.2.0",
    }),
    "0.2.0",
  );
  // Versions are compared by their numbers, not as text.
  assert.equal(
    firstReading({
      newestWithout: "0.9.0",
      released: ["0.9.0", "0.10.0", "0.9.5"],
      declared: "0.11.0",
    }),
    "0.9.5",
  );
  // A declared version no newer than the newest without it has no first.
  assert.equal(
    firstReading({ newestWithout, released: earlier, declared: "0.1.1" }),
    undefined,
  );
});

test("the check refuses each release whose construct floor at an outside issuer is not the first release that reads the standard path, and a pre-release of that release (#389)", () => {
  const newestWithout = "0.1.1";
  const earlier = ["0.1.0", "0.1.1"];
  const mismatch = (floor, first) =>
    new RegExp(
      `^The construct's lowest agent version at an outside issuer is ${floor}, but the first release whose agent reads the standard path is ${first}\\.`,
    );
  for (const [floor, declared, released, refused] of [
    // The first release, and a later one that keeps its floor.
    ["0.2.0", "0.2.0", earlier, undefined],
    ["0.2.0", "0.2.1", [...earlier, "0.2.0"], undefined],
    ["0.2.0", "0.2.1-rc.1", [...earlier, "0.2.0"], undefined],
    // A later release that raises it, which tells the first's agent to update.
    ["0.2.1", "0.2.1", [...earlier, "0.2.0"], mismatch("0.2.1", "0.2.0")],
    // A floor under the first, which lets 0.1.1's agent run with no word.
    ["0.1.1", "0.2.0", earlier, mismatch("0.1.1", "0.2.0")],
    // A release cut under another number than the floor's.
    ["0.2.0", "0.1.2", earlier, mismatch("0.2.0", "0.1.2")],
    ["0.2.0", "0.3.0", earlier, mismatch("0.2.0", "0.3.0")],
    // A pre-release of the first, whose own agent is below it and would be told to
    // update by the construct of its own release: the ticket's candidate carries the
    // normal version.
    [
      "0.2.0",
      "0.2.0-rc.1",
      earlier,
      /^The version declared, 0\.2\.0-rc\.1, is a pre-release of 0\.2\.0/,
    ],
    // A version that is not past the newest release without it.
    ["0.2.0", "0.1.1", earlier, /^The version declared, 0\.1\.1, is not newer/],
  ]) {
    const said = refusal({ floor, declared, newestWithout, released });
    const row = JSON.stringify({ floor, declared, released });
    if (refused === undefined) assert.equal(said, undefined, row);
    else assert.match(said ?? "", refused, row);
  }
});

// What crates.io's index answered for zae-tunnel-agent on 2026-12-12
// (`curl https://index.crates.io/za/e-/zae-tunnel-agent`), cut to the fields the check
// reads.
const PUBLISHED = [
  { name: "zae-tunnel-agent", vers: "0.0.0", yanked: true },
  { name: "zae-tunnel-agent", vers: "0.1.0", yanked: false },
  { name: "zae-tunnel-agent", vers: "0.1.1", yanked: false },
];

/** A stand-in of crates.io's index, which answers each path as `answers` says. */
let index;
let answers;
before(async () => {
  index = createServer((request, response) => {
    const answer = answers[request.url] ?? { status: 404, lines: [] };
    response.writeHead(answer.status, { "content-type": "text/plain" });
    response.end(answer.lines.map((line) => JSON.stringify(line)).join("\n"));
  });
  await new Promise((done) => index.listen(0, "127.0.0.1", done));
});
after(() => index.close());

const AGENT = "/za/e-/zae-tunnel-agent";

/** Runs the check at the stand-in, and gives its exit status and what it printed. */
const check = async () => {
  const at = `http://127.0.0.1:${index.address().port}`;
  try {
    const { stdout, stderr } = await promisify(execFile)("node", [script, at]);
    return { status: 0, printed: stdout + stderr };
  } catch (error) {
    return { status: error.code, printed: error.stdout + error.stderr };
  }
};

test("this checkout's floor at an outside issuer is the first release whose agent reads the standard path, as crates.io's releases of the agent stand (#389)", async () => {
  assert.ok(floor, "the construct's OUTSIDE_ISSUER_AGENT_VERSION is not found");
  assert.ok(declared, "the root Cargo.toml declares no version");
  // Once the version declared is past the floor, the floor's own release is on
  // crates.io, which the copy of 2026-12-12 above is not.
  const release = declared.split("-")[0];
  const past = release.localeCompare(floor, "en", { numeric: true }) > 0;
  const lines = past
    ? [...PUBLISHED, { name: "zae-tunnel-agent", vers: floor, yanked: false }]
    : PUBLISHED;
  answers = { [AGENT]: { status: 200, lines } };
  const { status, printed } = await check();
  assert.equal(status, 0, printed);
  assert.match(
    printed,
    new RegExp(`the lowest agent version at an outside issuer is ${floor}`),
  );
});

test("a release stops when a release of the agent after the newest without the standard path is lower than the floor (#389)", async () => {
  answers = {
    [AGENT]: {
      status: 200,
      lines: [
        ...PUBLISHED,
        { name: "zae-tunnel-agent", vers: "0.1.2", yanked: false },
      ],
    },
  };
  const { status, printed } = await check();
  assert.equal(status, 1, printed);
  assert.match(
    printed,
    new RegExp(
      `::error::The construct's lowest agent version at an outside issuer is ${floor}, but the first release whose agent reads the standard path is 0\\.1\\.2`,
    ),
  );
  // A yanked release is no release.
  answers = {
    [AGENT]: {
      status: 200,
      lines: [
        ...PUBLISHED,
        { name: "zae-tunnel-agent", vers: "0.1.2", yanked: true },
      ],
    },
  };
  assert.equal((await check()).status, 0);
});

test("a release stops when crates.io's index of the agent cannot be read (#389)", async () => {
  for (const answer of [
    { status: 404, lines: [] },
    { status: 500, lines: [] },
  ]) {
    answers = { [AGENT]: answer };
    const { status, printed } = await check();
    assert.equal(status, 1, printed);
    assert.match(printed, new RegExp(`::error::.*answered ${answer.status}`));
  }
});
