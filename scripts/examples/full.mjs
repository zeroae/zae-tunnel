// The full list of the examples (#88): the Rust example proves the protocol's limits
// once against the test deployment, since every client runs the same core. It runs every
// week and on request, on Linux (.github/workflows/examples.yml), and on the owner's own
// machine before a release, where `--enforce-speed` makes the two speed numbers count.
//
// Each check is one or more of the Rust example's commands, over clients of their own.
// The cap's runs first, while no other session is live, then the hybrid key exchange's,
// which changes what the run's tunnel requires and sets it back, and two run in the
// background while the rest run one after another: a quiet stream and a sleeping client,
// which take the longest. `sessions` is how many sessions each starts, which the run's count of what
// AWS lists must equal: that is the bill. What a check asks of AWS, and what the agent
// printed, it has from `it`, which run.mjs sets up.
import { chmodSync, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import {
  CLOCK_SKEW,
  GIVE_WAY,
  holdRecord,
  publicKeyOf,
  speedProblems,
  subsetRecord,
} from "./parts.mjs";

/** What each way of the rate moves: 1 GB. */
const RATE_BYTES = 1_000_000_000;

/** How many live sessions an owner may have, as the test deployment has it. */
const CAP = 10;

/** How many streams are open at once, to two services. */
const STREAMS = 100;

/** How long a stream is quiet, a client asleep, the network cut and a stream held. */
const QUIET_SECONDS = 25 * 60;
const ASLEEP_SECONDS = 10 * 60;
const CUT_SECONDS = 60;
// The test deployment's grant lives two minutes: one is renewed at least once.
const HELD_SECONDS = 180;

/**
 * How long the agent may take to say that its broker took a change of what the tunnel
 * requires of its encryption: its next look, at most 2 seconds away, and a report.
 */
const TAKEN = 20_000;

/** The services the full list needs beyond the short subset's, each to the test app's echo. */
export const MORE_SERVICES = ["echo-2", "gone"];

const minutes = (count) => count * 60_000;

/**
 * The longest a run of the examples takes: the full list's job in examples.yml, which
 * scripts/repository.test.mjs holds to it. A tunnel of a run that started longer ago was
 * left by one that stopped mid-way.
 */
export const LONGEST_RUN = minutes(130);

/**
 * How long a release's run gives way to another run's tunnel: as long as that run can
 * take, so that a release fails only on a tunnel that no run will remove (#91). A tunnel
 * that a run named on a clock ahead by `CLOCK_SKEW` is that much older than it looks,
 * and `makeRoom` removes it once it is older than `LONGEST_RUN` by a listing after the
 * moment it reaches it: a minute covers the listing, which comes every 30 seconds.
 * examples.yml's run job has this time beside its list's (scripts/repository.test.mjs).
 */
export const RELEASE_GIVE_WAY = LONGEST_RUN + CLOCK_SKEW + minutes(1);

/**
 * The full list, in the order it runs. `minutes` is how long a check may take: past it,
 * it fails, and the run goes on. Those in the background run beside the rest, so the
 * job's own time is what the others take one after another, with five minutes to spare
 * (scripts/examples.test.mjs).
 */
export const FULL_LIST = [
  {
    name: "cap",
    // Ten sessions started one after another, and their ends, took at most 29 s
    // (docs/research/2026-12-10-how-long-the-full-list-takes.md).
    minutes: 7,
    title: 'the cap: the eleventh live session gets "cap reached"',
    // The eleventh is refused before one is started.
    sessions: CAP,
    run: cap,
  },
  {
    name: "hybrid",
    // A session and two changes take seconds.
    minutes: 1,
    title:
      "the hybrid key exchange: the test app answers through the run's tunnel set to hybrid on its device",
    sessions: 1,
    run: hybrid,
  },
  {
    name: "quiet",
    minutes: 35,
    title: `a quiet stream: one that says nothing for ${QUIET_SECONDS / 60} minutes survives`,
    sessions: 1,
    background: true,
    run: (it, limit) =>
      it.rust(["quiet", it.broker, it.tunnel, "echo", String(QUIET_SECONDS)], {
        timeout: limit,
      }),
  },
  {
    name: "asleep",
    minutes: 25,
    title: `a sleeping client: suspended for ${ASLEEP_SECONDS / 60} minutes, it resumes with its streams`,
    sessions: 1,
    background: true,
    run: (it, limit) =>
      it.rust(
        ["asleep", it.broker, it.tunnel, "echo", String(ASLEEP_SECONDS)],
        { timeout: limit },
      ),
  },
  {
    name: "rate",
    minutes: 35,
    title:
      "the rate: 1 GB each way with a matching checksum, and a small echo meanwhile",
    sessions: 1,
    run: rate,
  },
  {
    name: "streams",
    minutes: 5,
    title: `many streams: ${STREAMS} at once to two services, over one session`,
    sessions: 1,
    run: (it, limit) =>
      it.rust(
        ["streams", it.broker, it.tunnel, "echo", "echo-2", String(STREAMS)],
        { timeout: limit },
      ),
  },
  {
    name: "cut",
    minutes: 10,
    title: `a network cut: ${CUT_SECONDS} s in the middle of a transfer, which completes intact`,
    sessions: 1,
    run: (it, limit) =>
      it.rust(["cut", it.broker, it.tunnel, "echo", String(CUT_SECONDS)], {
        timeout: limit,
      }),
  },
  {
    name: "renewal",
    minutes: 8,
    title: "renewal: a session outlasts a grant",
    sessions: 1,
    run: renewal,
  },
  {
    name: "lost",
    minutes: 7,
    title:
      'a lost session: ended from outside, its streams end with "session lost", and the next connection works',
    // The one that is lost, and the next connection's.
    sessions: 2,
    run: lost,
  },
  {
    name: "expired",
    minutes: 10,
    title:
      'an expired grant: with renewal withheld, the stream ends with "grant expired"',
    sessions: 1,
    run: (it, limit) =>
      it.rust(["expired", it.broker, it.tunnel, "echo"], { timeout: limit }),
  },
  {
    name: "stranger",
    minutes: 5,
    title: "a stranger: a session with no grant gets a silent close",
    sessions: 1,
    run: stranger,
  },
  {
    name: "unknown",
    minutes: 7,
    title:
      'an unknown service: a stream to one the device removed gets "service unknown"',
    sessions: 1,
    run: unknown,
  },
];

const USAGE =
  "usage: node scripts/examples/run.mjs [--full [--only <check>,...] [--enforce-speed]] [--release] <folder of the programs>";

/** The run's options, from its arguments. */
export function options(argv) {
  let full = false;
  let enforceSpeed = false;
  let release = false;
  let only;
  let folder;
  for (let index = 0; index < argv.length; index += 1) {
    const argument = argv[index];
    if (argument === "--full") full = true;
    else if (argument === "--enforce-speed") enforceSpeed = true;
    else if (argument === "--release") release = true;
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
  const giveWay = release ? RELEASE_GIVE_WAY : GIVE_WAY;
  return { folder, full, enforceSpeed, only, giveWay };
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
    const checked = it.check(check.title, () => bounded(it, check));
    if (check.background) behind.push(checked);
    else await checked;
  }
  await Promise.all(behind);
}

/**
 * Runs a check for its minutes at most. Past them, the programs it started are stopped,
 * and it fails once it has ended, so that none of them holds a session into the next.
 */
async function bounded(it, check) {
  const limit = minutes(check.minutes);
  const late = new AbortController();
  const own = {
    ...it,
    rust: (args, options) => it.rust(args, { ...options, signal: late.signal }),
    startRust: (...args) => {
      const program = it.startRust(...args);
      late.signal.addEventListener("abort", () => program.stop(), {
        once: true,
      });
      return program;
    },
  };
  const running = check.run(own, limit);
  let timer;
  const over = new Promise((resolve) => {
    timer = setTimeout(resolve, limit, true);
  });
  const ranOver = await Promise.race([
    running.then(
      () => false,
      () => false,
    ),
    over,
  ]);
  clearTimeout(timer);
  if (!ranOver) return running;
  late.abort();
  await running.catch(() => {});
  throw new Error(`${check.name} took longer than ${limit / 1000} s`);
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
  const holders = [];
  const failure = await tenAndAnEleventh(it, holders).then(
    () => undefined,
    (error) => error,
  );
  // Each one, before any failure is told: one that is still there holds a session.
  for (const holder of holders) holder.end();
  const ended = await Promise.allSettled(
    holders.map((holder, index) =>
      exitedWell(holder, minutes(2), `cap ${index + 1}`),
    ),
  );
  const unended = ended.find(({ status }) => status === "rejected")?.reason;
  // What failed first is told, and a holder's end only when nothing failed before.
  if (failure && unended) it.log(unended.message);
  if (failure ?? unended) throw failure ?? unended;
}

async function tenAndAnEleventh(it, holders) {
  const held = ["held", it.broker, it.tunnel, "echo"];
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
}

/**
 * The run's tunnel set to `hybrid` on its own device, where it then takes a session of the
 * second encryption protocol alone (ADR-0003-001, decision 9), the Rust example's session to the
 * test app's echo through it, and the tunnel set back to `any` for the checks after it, also
 * where that failed: the client offers both, so a session that carries bytes is one of the
 * second. Before the quiet stream and the sleeping client start, whose sessions are of the
 * second protocol too, since an agent lists it first, and would end were one of the first.
 * Each change counts once the agent says that its broker took it, since the broker grants by
 * what the agent last reported.
 */
async function hybrid(it, limit) {
  const within = Math.min(TAKEN, limit / 3);
  const failure = await (async () => {
    await requires(it, "hybrid", "requires the hybrid key exchange", within);
    await it.rust([it.broker, it.tunnel, "echo"], { timeout: limit });
  })().then(
    () => undefined,
    (error) => error,
  );
  const back = await requires(
    it,
    "any",
    "takes a session of either encryption protocol",
    within,
  ).then(
    () => undefined,
    (error) => error,
  );
  // What failed first is told, and the way back only when nothing failed before.
  if (failure && back) it.log(back.message);
  if (failure ?? back) throw failure ?? back;
}

/** Sets what the tunnel requires, and waits for the agent to say that its broker knows. */
async function requires(it, word, said, within) {
  const before = it.agentLines().length;
  await it.onDevice("set", it.tunnel, "--encryption", word);
  const line = `${it.tunnel}: ${said}`;
  const until = Date.now() + within;
  const known = () =>
    it
      .agentLines()
      .slice(before)
      .some((each) => each.startsWith(line));
  while (!known()) {
    if (Date.now() > until)
      throw new Error(
        `the agent did not say that its broker knows that ${it.tunnel} ${said}`,
      );
    await new Promise((resolve) =>
      setTimeout(resolve, Math.min(1_000, within / 10)),
    );
  }
  it.log(line);
}

/** 1 GB each way, the echo's median meanwhile, and the two numbers, recorded. */
async function rate(it, limit) {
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
    { timeout: limit },
  );
  Object.assign(it.record, subsetRecord(stdout));
  const problems = speedProblems(it.record, it.enforceSpeed);
  if (problems.length > 0) throw new Error(problems.join("; "));
}

/** A stream held for longer than a grant lives, with further grants. */
async function renewal(it, limit) {
  const stdout = await it.rust(
    ["hold", it.broker, it.tunnel, "echo", String(HELD_SECONDS)],
    { timeout: limit },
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
  const { sessions, terminateSession } = it;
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
  const said = it.agentLines().length;
  await it.startSessionOutside(it.node, it.document, plugin, answer);
  await it.rust([
    "stranger",
    answer,
    it.registration.tunnel,
    publicKeyOf(it.registration.encryption_key),
  ]);
  // The close is the device's, and not one for another reason, as a token AWS refused.
  const refused = it
    .agentLines()
    .slice(said)
    .some((line) =>
      /let nobody into a session: not a client the broker vouched for/.test(
        line,
      ),
    );
  if (!refused) throw new Error("the device did not say that it let nobody in");
}

/** A stream to a service that the device removed while the session held its grant. */
async function unknown(it) {
  const program = it.startRust("unknown", [
    "unknown",
    it.broker,
    it.tunnel,
    "gone",
  ]);
  try {
    await program.line(/^ready$/, minutes(2));
    await it.onDevice("service", "remove", it.tunnel, "gone");
    await exitedWell(program, minutes(10), "unknown");
  } finally {
    await program.stop();
  }
}
