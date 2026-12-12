// Checks, before a release builds anything, that the construct's lowest agent version at
// an issuer outside the deployment (`OUTSIDE_ISSUER_AGENT_VERSION` in
// packages/zae-tunnel-cdk/src/broker.ts) is the first release whose agent reads a broker's
// addresses at the standard path (#389; spec #360, decision 44). A floor above it tells
// that release's agent, and every one after it up to the floor, that a newer one is
// needed when none is; one below it lets an agent that cannot confirm the broker's
// addresses run with no word.
//
// The newest release whose agent does not read the standard path is the one whose agent
// the joined tests run as crates.io has it (`zae-tunnel-agent-0-1` in
// crates/zae-tunnel/Cargo.toml, crates/zae-tunnel/tests/joined/released.rs), and every
// release after it reads the path. So the first that does is the lowest release of the
// agent on crates.io above that one, or, with none published yet, the release being
// made. A pre-release is no release, since the construct takes none as a floor: the
// release it comes before stands for it. A pre-release of the first release itself
// stops, since its own agent is below the floor.
//
//   node scripts/ci/release-agent-floor.mjs [<crates.io's index, https://index.crates.io>]
import { readFileSync } from "node:fs";
import { join } from "node:path";

/** `[major, minor, patch]` of a version, and its pre-release name or "". */
const parts = (version) => {
  const found = /^(\d+)\.(\d+)\.(\d+)(?:-([^+]+))?(?:\+.*)?$/.exec(version);
  if (!found) throw new Error(`${version} is no version`);
  return {
    numbers: found.slice(1, 4).map(Number),
    pre: found[4] ?? "",
  };
};

/** Compares two releases' numbers. */
const compare = (a, b) => {
  const [x, y] = [parts(a).numbers, parts(b).numbers];
  for (let at = 0; at < 3; at += 1) {
    if (x[at] !== y[at]) return x[at] - y[at];
  }
  return 0;
};

/**
 * The first release whose agent reads the standard path: the lowest of `released`, the
 * agent's releases on crates.io, and the release that `declared` is or comes before,
 * above `newestWithout`. None when `declared` is not above it.
 */
export const firstReading = ({ newestWithout, released, declared }) => {
  const release = parts(declared).numbers.join(".");
  if (compare(release, newestWithout) <= 0) return undefined;
  return [...released.filter((version) => parts(version).pre === ""), release]
    .filter((version) => compare(version, newestWithout) > 0)
    .sort(compare)[0];
};

/**
 * Why a release that declares `declared` stops, when its construct's `floor` is not the
 * first release whose agent reads the standard path; none when it may go on.
 */
export const refusal = ({ floor, declared, newestWithout, released }) => {
  const first = firstReading({ newestWithout, released, declared });
  if (first === undefined) {
    return `The version declared, ${declared}, is not newer than ${newestWithout}, the newest release whose agent does not read the standard path`;
  }
  if (floor !== first) {
    return `The construct's lowest agent version at an outside issuer is ${floor}, but the first release whose agent reads the standard path is ${first}. Set OUTSIDE_ISSUER_AGENT_VERSION in packages/zae-tunnel-cdk/src/broker.ts to ${first}; or, if ${first}'s agent does not read the standard path, pin zae-tunnel-agent-0-1 in crates/zae-tunnel/Cargo.toml to the newest release whose agent does not`;
  }
  // Semantic Versioning puts a pre-release below its release, so its agent would be told
  // that a newer one is needed at a broker its own construct deployed.
  if (parts(declared).pre !== "" && compare(declared, floor) === 0) {
    return `The version declared, ${declared}, is a pre-release of ${floor}, the first release whose agent reads the standard path: its own agent is below that, and would be told at a broker of an outside issuer that a newer one is needed. Release ${floor} with its normal version`;
  }
  return undefined;
};

/** The one match of `pattern` in the file at `path`, or a stop that names both. */
const read = (root, path, pattern) => {
  const found = pattern.exec(readFileSync(join(root, path), "utf8"))?.[1];
  if (!found) throw new Error(`${path} has no line that matches ${pattern}`);
  return found;
};

/** The versions of zae-tunnel-agent that crates.io's index holds and has not yanked. */
const releasedAt = async (index) => {
  const address = `${index}/za/e-/zae-tunnel-agent`;
  const answer = await fetch(address, { signal: AbortSignal.timeout(30_000) });
  if (answer.status !== 200) {
    throw new Error(
      `crates.io's index of the agent, ${address}, answered ${answer.status}`,
    );
  }
  return (await answer.text())
    .split("\n")
    .filter((line) => line.trim())
    .map((line) => JSON.parse(line))
    .filter((entry) => !entry.yanked)
    .map((entry) => entry.vers);
};

const main = async ([index = "https://index.crates.io"]) => {
  const root = join(import.meta.dirname, "../..");
  const floor = read(
    root,
    "packages/zae-tunnel-cdk/src/broker.ts",
    /^const OUTSIDE_ISSUER_AGENT_VERSION = "(.+)";$/m,
  );
  const declared = read(root, "Cargo.toml", /^version = "(.+)"$/m);
  const newestWithout = read(
    root,
    "crates/zae-tunnel/Cargo.toml",
    /^zae-tunnel-agent-0-1 = \{ package = "zae-tunnel-agent", version = "=(.+)" \}$/m,
  );
  const refused = refusal({
    floor,
    declared,
    newestWithout,
    released: await releasedAt(index),
  });
  if (refused !== undefined) throw new Error(refused);
  console.log(
    `the lowest agent version at an outside issuer is ${floor}, the first release whose agent reads the standard path`,
  );
};

if (import.meta.main) {
  main(process.argv.slice(2)).catch((error) => {
    console.error(`::error::${error.message}`);
    process.exit(1);
  });
}
