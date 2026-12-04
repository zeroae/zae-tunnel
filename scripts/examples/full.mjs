// The full list of the examples (#88): the Rust example proves the protocol's limits
// once against the test deployment, since every client runs the same core. It runs every
// week and on request, on Linux (.github/workflows/examples.yml), and on the owner's own
// machine before a release, where `--enforce-speed` makes the two speed numbers count.
//
// Each check is one or more of the Rust example's commands, over clients of their own.
// The cap's runs first, while no other session is live, and two run in the background
// while the rest run one after another: a quiet stream and a sleeping client, which take
// the longest. `sessions` is how many sessions each starts, which the run's count of what
// AWS lists must equal: that is the bill.
import { chmodSync, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { sessions, startSessionOutside, terminateSession } from "./aws.mjs";
import {
  holdRecord,
  publicKeyOf,
  speedProblems,
  subsetRecord,
} from "./parts.mjs";

/** What each way of the rate moves: 1 GB. */
const RATE_BYTES = 1_000_000_000;

/** How many live sessions an owner may have, as the test deployment has it. */
const CAP = 10;

/** How many streams are open at once, to two mappings. */
const STREAMS = 100;

/** How long a stream is quiet, a client asleep, the network cut and a stream held. */
const QUIET_SECONDS = 25 * 60;
const ASLEEP_SECONDS = 10 * 60;
const CUT_SECONDS = 60;
// The test deployment's grant lives two minutes: one is renewed at least once.
const HELD_SECONDS = 180;

/** The mappings the full list needs beyond the short subset's, each to the test app's echo. */
export const MORE_MAPPINGS = ["echo-2", "gone"];

const minutes = (count) => count * 60_000;

/** The full list, in the order it runs. */
export const FULL_LIST = [
  {
    name: "cap",
    title: 'the cap: the eleventh live session gets "cap reached"',
    // The eleventh is refused before one is started.
    sessions: CAP,
    run: cap,
  },
  {
    name: "quiet",
    title: `a quiet stream: one that says nothing for ${QUIET_SECONDS / 60} minutes survives`,
    sessions: 1,
    background: true,
    run: (it) =>
      it.rust(["quiet", it.broker, it.tunnel, "echo", String(QUIET_SECONDS)], {
        timeout: minutes(QUIET_SECONDS / 60 + 10),
      }),
  },
  {
    name: "asleep",
    title: `a sleeping client: suspended for ${ASLEEP_SECONDS / 60} minutes, it resumes with its streams`,
    sessions: 1,
    background: true,
    run: (it) =>
      it.rust(
        ["asleep", it.broker, it.tunnel, "echo", String(ASLEEP_SECONDS)],
        { timeout: minutes(ASLEEP_SECONDS / 60 + 10) },
      ),
  },
  {
    name: "rate",
    title:
      "the rate: 1 GB each way with a matching checksum, and a small echo meanwhile",
    sessions: 1,
    run: rate,
  },
  {
    name: "streams",
    title: `many streams: ${STREAMS} at once to two mappings, over one session`,
    sessions: 1,
    run: (it) =>
      it.rust(
        ["streams", it.broker, it.tunnel, "echo", "echo-2", String(STREAMS)],
        { timeout: minutes(10) },
      ),
  },
  {
    name: "cut",
    title: `a network cut: ${CUT_SECONDS} s in the middle of a transfer, which completes intact`,
    sessions: 1,
    run: (it) =>
      it.rust(["cut", it.broker, it.tunnel, "echo", String(CUT_SECONDS)], {
        timeout: minutes(15),
      }),
  },
  {
    name: "renewal",
    title: "renewal: a session outlasts a grant",
    sessions: 1,
    run: renewal,
  },
  {
    name: "lost",
    title:
      'a lost session: ended from outside, its streams end with "session lost", and the next connection works',
    // The one that is lost, and the next connection's.
    sessions: 2,
    run: lost,
  },
  {
    name: "expired",
    title:
      'an expired grant: with renewal withheld, the stream ends with "grant expired"',
    sessions: 1,
    run: (it) =>
      it.rust(["expired", it.broker, it.tunnel, "echo"], {
        timeout: minutes(15),
      }),
  },
  {
    name: "stranger",
    title: "a stranger: a session with no grant gets a silent close",
    sessions: 1,
    run: stranger,
  },
  {
    name: "unknown",
    title:
      'an unknown mapping: a stream to one the box removed gets "mapping unknown"',
    sessions: 1,
    run: unknown,
  },
];

const USAGE =
  "usage: node scripts/examples/run.mjs [--full [--only <check>,...] [--enforce-speed]] <folder of the programs>";

/** The run's options, from its arguments. */
export function options(argv) {
  let full = false;
  let enforceSpeed = false;
  let only;
  let folder;
  for (let index = 0; index < argv.length; index += 1) {
    const argument = argv[index];
    if (argument === "--full") full = true;
    else if (argument === "--enforce-speed") enforceSpeed = true;
    else if (argument === "--only" && index + 1 < argv.length) {
      index += 1;
      only = argv[index].split(",");
    } else if (argument.startsWith("--") || folder !== undefined) {
      throw new Error(USAGE);
    } else folder = argument;
  }
  if (folder === undefined) throw new Error(USAGE);
  if (only && !full) throw new Error(`--only takes --full: ${USAGE}`);
  if (enforceSpeed && !full)
    throw new Error(`--enforce-speed takes --full: ${USAGE}`);
  const known = FULL_LIST.map((check) => check.name);
  for (const name of only ?? []) {
    if (!known.includes(name))
      throw new Error(
        `no check ${name}: the full list has ${known.join(", ")}`,
      );
  }
  return { folder, full, enforceSpeed, only };
}

/** The checks of the full list that `only` names, in the list's order, or all. */
export function checksOf(only) {
  return FULL_LIST.filter((check) => !only || only.includes(check.name));
}

/**
 * Runs the checks, each through `it.check`, those in the background beside the rest, and
 * returns once all are done. `it` has what the run set up (see run.mjs).
 */
export async function runFull(it, checks) {
  const behind = [];
  for (const check of checks) {
    const checked = it.check(check.title, () => check.run(it));
    if (check.background) behind.push(checked);
    else await checked;
  }
  await Promise.all(behind);
}

/** Waits for a promise, for so long at most. */
function within(promise, timeout, what) {
  let timer;
  const late = new Promise((_, reject) => {
    timer = setTimeout(
      () => reject(new Error(`${what} took longer than ${timeout / 1000} s`)),
      timeout,
    );
  });
  return Promise.race([promise, late]).finally(() => clearTimeout(timer));
}

/** Fails, with what a program printed, unless it exited with 0. */
async function exitedWell(program, timeout, what) {
  const code = await within(program.exit, timeout, what);
  if (code !== 0)
    throw new Error(`${what} exited with ${code}: ${program.lines.join("\n")}`);
}

/**
 * Ten clients, each a process of its own that holds a session, and an eleventh, which the
 * broker refuses. One process holds one session per tunnel.
 */
async function cap(it) {
  const held = ["held", it.broker, it.tunnel, "echo"];
  const holders = [];
  try {
    for (let index = 1; index <= CAP; index += 1) {
      const holder = it.startRust(`cap ${index}`, held, { stdin: true });
      holders.push(holder);
      await holder.line(/^ready$/, minutes(2));
    }
    // With no standard input, one that is let in ends at once.
    const eleventh = await it.rust(held).then(
      () => undefined,
      (error) => error.message,
    );
    if (eleventh === undefined)
      throw new Error(`the eleventh live session was let in`);
    if (!/cap reached/.test(eleventh))
      throw new Error(`the eleventh live session got: ${eleventh}`);
    it.log(`the eleventh live session got: ${eleventh}`);
  } finally {
    for (const holder of holders) holder.end();
    for (const [index, holder] of holders.entries())
      await exitedWell(holder, minutes(2), `cap ${index + 1}`);
  }
}

/** 1 GB each way, the echo's median meanwhile, and the two numbers, recorded. */
async function rate(it) {
  const stdout = await it.rust(
    [
      "subset",
      it.broker,
      it.tunnel,
      "echo",
      "sink",
      "source",
      String(RATE_BYTES),
    ],
    { timeout: minutes(60) },
  );
  Object.assign(it.record, subsetRecord(stdout));
  const problems = speedProblems(it.record, it.enforceSpeed);
  if (problems.length > 0) throw new Error(problems.join("; "));
}

/** A stream held for longer than a grant lives, with further grants. */
async function renewal(it) {
  const stdout = await it.rust(
    ["hold", it.broker, it.tunnel, "echo", String(HELD_SECONDS)],
    { timeout: minutes(HELD_SECONDS / 60 + 5) },
  );
  const held = holdRecord(stdout);
  it.record.furtherGrants = held.furtherGrants;
  if (held.sessions !== 1 || !(held.furtherGrants >= 1))
    throw new Error(
      `${held.sessions} sessions and ${held.furtherGrants} further grants, and one session with at least one further grant were expected`,
    );
}

/** A session ended from outside, with the account's own credentials. */
async function lost(it) {
  const before = new Set(await sessions(it.node, it.since, "Active"));
  const program = it.startRust("lost", ["lost", it.broker, it.tunnel, "echo"]);
  try {
    await program.line(/^ready$/, minutes(2));
    // AWS lists a session that started a moment ago soon after.
    let fresh = [];
    const until = Date.now() + minutes(1);
    while (fresh.length === 0 && Date.now() < until) {
      const live = await sessions(it.node, it.since, "Active");
      fresh = live.filter((id) => !before.has(id));
      if (fresh.length === 0) await new Promise((r) => setTimeout(r, 3_000));
    }
    if (fresh.length !== 1)
      throw new Error(
        `AWS lists ${fresh.length} new live sessions, and one was expected`,
      );
    it.log(`ending ${fresh[0]} from outside`);
    await terminateSession(fresh[0]);
    await exitedWell(program, minutes(10), "lost");
  } finally {
    await program.stop();
  }
}

/**
 * A session that the account's own credentials start, as AWS's command line does, with
 * a stand-in for AWS's plugin that keeps AWS's answer, and the stranger that speaks
 * over it.
 */
async function stranger(it) {
  const plugin = join(it.work, "plugin");
  mkdirSync(plugin, { recursive: true });
  const answer = join(it.work, "stranger.json");
  const standIn = join(plugin, "session-manager-plugin");
  // A version older than the one that takes the answer from the environment, so that
  // it is the first argument.
  writeFileSync(
    standIn,
    [
      "#!/bin/sh",
      'if [ "$1" = --version ]; then echo 1.0.0.0; exit 0; fi',
      'printf %s "$1" > "$ZAE_TUNNEL_STRANGER_ANSWER"',
      "",
    ].join("\n"),
  );
  chmodSync(standIn, 0o755);
  await startSessionOutside(it.node, it.document, plugin, answer);
  await it.rust([
    "stranger",
    answer,
    it.registration.tunnel,
    publicKeyOf(it.registration.encryption_key),
  ]);
}

/** A stream to a mapping that the box removed while the session held its grant. */
async function unknown(it) {
  const program = it.startRust("unknown", [
    "unknown",
    it.broker,
    it.tunnel,
    "gone",
  ]);
  try {
    await program.line(/^ready$/, minutes(2));
    await it.onBox("mapping", "remove", it.tunnel, "gone");
    await exitedWell(program, minutes(10), "unknown");
  } finally {
    await program.stop();
  }
}
