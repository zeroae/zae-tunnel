// The command line's client document, as the site serves it (spec #360, decision 56 and
// site assumption SA7). Its address is the command line's client id at every issuer that
// takes client documents, and such an issuer fetches it at each sign-in, so what is
// served there is the file of site-root/, which scripts/version_handbook.py publishes.
// This is the one test of a pull request that asks the network for anything: a public
// address, with no credentials. A release's run of the checks sets
// CLIENT_DOCUMENT_CHECK=strict (.github/workflows/checks.yml), and then nothing but the
// file, served, passes; an ordinary run skips the comparison where the site is not
// reached or has no document yet.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import { createServer as createConnectionServer } from "node:net";
import { join } from "node:path";
import { after, before, test } from "node:test";

const root = join(import.meta.dirname, "..");
const file = JSON.parse(
  readFileSync(join(root, "site-root/oauth/cli.json"), "utf8"),
);

/**
 * Fetches `address` as an issuer does (`crates/zae-tunnel-issuer/src/documents.rs`),
 * following no redirect, and holds what is served there to `document`: an answer of 200,
 * served as JSON, and the same document, which gives `{ compared: true }`. Two things
 * fail nothing unless the run is `strict`, and give `{ compared: false }` with the
 * `reason` to show: an answer of 404, a document that has not been published, and no
 * whole answer, a site that this machine's network does not reach or loses on the way.
 * An answer that was received whole and is neither fails in every run.
 */
const served = async (address, document, { strict }) => {
  let answer;
  let text;
  try {
    answer = await fetch(address, {
      headers: { accept: "application/json" },
      redirect: "manual",
      signal: AbortSignal.timeout(30_000),
    });
    // The whole answer, since a connection may go after its headers came.
    text = await answer.text();
  } catch (error) {
    // The first of these that says anything: a connection refused at every address of
    // a name has its reason in the code alone.
    const why =
      error.cause?.message || error.cause?.code || error.message || error.name;
    const said = `${address} could not be reached (${why})`;
    assert.ok(!strict, said);
    return {
      compared: false,
      reason: `NOT REACHED: ${said}, so nothing was compared`,
    };
  }
  if (answer.status === 404 && !strict) {
    return {
      compared: false,
      reason: `NOT PUBLISHED YET: ${address} answered 404, so nothing was compared (#377)`,
    };
  }
  assert.equal(answer.status, 200, `${address} answered ${answer.status}`);
  const kind = (answer.headers.get("content-type") ?? "")
    .split(";")[0]
    .trim()
    .toLowerCase();
  assert.equal(kind, "application/json", `${address} is not served as JSON`);
  let published;
  try {
    published = JSON.parse(text);
  } catch (error) {
    assert.fail(
      `${address} serves what is no JSON (${error.message}): ${text.slice(0, 200)}`,
    );
  }
  assert.deepEqual(
    published,
    document,
    `${address} serves another document than the file`,
  );
  return { compared: true };
};

// A stand-in for the site, on loopback, for what the check makes of each answer.
const answers = {
  "/same.json": [
    200,
    "application/json; charset=utf-8",
    JSON.stringify(file, null, 4),
  ],
  "/another.json": [
    200,
    "application/json",
    JSON.stringify({ ...file, redirect_uris: [] }),
  ],
  "/as-text.json": [200, "text/plain", JSON.stringify(file)],
  "/moved.json": [302, "text/html", "", { location: "/same.json" }],
  "/broken.json": [500, "application/json", JSON.stringify(file)],
  "/not-json.json": [200, "application/json", "<!doctype html>"],
};
const site = createServer((request, response) => {
  if (request.url === "/hangs-up.json") return request.socket.destroy();
  // The headers of the file, then half of it, and the connection goes.
  if (request.url === "/cuts-off.json") {
    const body = JSON.stringify(file);
    response.writeHead(200, {
      "content-type": "application/json",
      "content-length": Buffer.byteLength(body),
    });
    response.write(body.slice(0, 10), () => request.socket.destroy());
    return;
  }
  const [status, kind, body, headers] = answers[request.url] ?? [
    404,
    "text/html",
    "Not Found",
  ];
  response.writeHead(status, { "content-type": kind, ...headers }).end(body);
});
before(
  () => new Promise((listening) => site.listen(0, "127.0.0.1", listening)),
);
after(() => site.close());
const at = (path) => `http://127.0.0.1:${site.address().port}${path}`;

// A port of loopback that answers nothing: it takes a connection and drops it. It is
// held for the whole run, since a port given back could be another test's by then.
const deaf = createConnectionServer((socket) => socket.destroy());
before(
  () => new Promise((listening) => deaf.listen(0, "127.0.0.1", listening)),
);
after(() => deaf.close());

// What the check makes of each answer, by mode: `true` for a document compared and the
// same, a pattern of the reason for a comparison skipped, or `fails` with a pattern of
// what the failure says. Only an ordinary run skips anything.
const fails = (said) => ({ fails: said });
const cases = [
  ["the file as JSON, however it is spaced", "/same.json", true, true],
  [
    "another document",
    "/another.json",
    fails(/serves another document than the file/),
    fails(/serves another document than the file/),
  ],
  [
    "the file as another type",
    "/as-text.json",
    fails(/is not served as JSON/),
    fails(/is not served as JSON/),
  ],
  ["a redirect", "/moved.json", fails(/answered 302/), fails(/answered 302/)],
  ["an error", "/broken.json", fails(/answered 500/), fails(/answered 500/)],
  [
    "what is no JSON",
    "/not-json.json",
    fails(/serves what is no JSON/),
    fails(/serves what is no JSON/),
  ],
  [
    "404, for a document not published yet",
    "/absent.json",
    /^NOT PUBLISHED YET: .* answered 404/,
    fails(/answered 404/),
  ],
  [
    "nothing, since the connection is dropped",
    () => `http://127.0.0.1:${deaf.address().port}/cli.json`,
    /^NOT REACHED: .* could not be reached \(.+\)/,
    fails(/could not be reached \(.+\)/),
  ],
  [
    "the file's headers, and hangs up before its end",
    "/cuts-off.json",
    /^NOT REACHED: .* could not be reached \(.+\)/,
    fails(/could not be reached \(.+\)/),
  ],
  [
    "nothing, and hangs up",
    "/hangs-up.json",
    /^NOT REACHED: .* could not be reached/,
    fails(/could not be reached/),
  ],
];
for (const [what, path, ordinary, onRelease] of cases) {
  for (const [mode, strict, expected] of [
    ["an ordinary run", false, ordinary],
    ["a release's run", true, onRelease],
  ]) {
    const outcome =
      expected === true
        ? "compares it"
        : expected.fails
          ? "fails"
          : "skips the comparison and says why";
    test(`a site that answers ${what}: ${mode} ${outcome}`, async () => {
      const address = typeof path === "string" ? at(path) : path();
      const check = served(address, file, { strict });
      if (expected.fails) {
        await assert.rejects(check, expected.fails);
      } else if (expected === true) {
        assert.deepEqual(await check, { compared: true });
      } else {
        const { compared, reason } = await check;
        assert.equal(compared, false);
        assert.match(reason, expected);
      }
    });
  }
}

// A change to the file fails this on its own pull request once the document is
// published, since the site serves the file of main: the document is the command line's
// one identity, and every released command line and every issuer that lists it rest on
// what is served, so a change to it is a decision of its own and not an edit.
test("the site serves the command line's client document as the repository holds it", async (t) => {
  const address = file.client_id;
  const strict = process.env.CLIENT_DOCUMENT_CHECK === "strict";
  const { compared, reason } = await served(address, file, { strict });
  if (!compared) {
    t.skip(reason);
    return;
  }
  t.diagnostic(`${address} serves the file`);
});
