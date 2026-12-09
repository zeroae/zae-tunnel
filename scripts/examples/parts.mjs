// The parts of the run that need no deployment: the test app's content, what the
// programs print, the count of sessions, and a teardown that runs to its end.
import { spawn } from "node:child_process";
import { createHash, createPrivateKey, createPublicKey } from "node:crypto";
import { Socket } from "node:net";
import { createInterface } from "node:readline";

/**
 * The test app's content: the numbers 0, 1, 2 and so on, each as eight bytes, least
 * significant first, cut off after `bytes` bytes (`examples/README.md`).
 */
export function content(bytes) {
  const buffer = Buffer.alloc(Math.ceil(bytes / 8) * 8);
  for (let number = 0; number * 8 < bytes; number += 1) {
    buffer.writeBigUInt64LE(BigInt(number), number * 8);
  }
  return buffer.subarray(0, bytes);
}

export const sha256 = (bytes) =>
  createHash("sha256").update(bytes).digest("hex");

/** The test app's report of what it received: the count and its SHA-256. */
export const report = (bytes) => `${bytes.length} ${sha256(bytes)}\n`;

/** Where each of the test app's services listens, from the lines it prints. */
export function testAppPorts(lines) {
  const ports = {};
  for (const line of lines) {
    const [, service, port] = /^(\w+) 127\.0\.0\.1:(\d+)$/.exec(line) ?? [];
    if (service) ports[service] = Number(port);
  }
  return ports;
}

/** What the Rust example's short subset printed, for the record. */
export function subsetRecord(output) {
  const number = (pattern) => {
    const found = pattern.exec(output)?.[1];
    return found === undefined ? undefined : Number(found);
  };
  return {
    sessions: number(/^sessions started: (\d+)$/m),
    echoDelayMs: number(/^echo delay, [^:]*: (\d+) ms$/m),
    sentBytesPerSecond: number(
      /^sent \d+ bytes in [\d.]+ s: (\d+) bytes a second/m,
    ),
    receivedBytesPerSecond: number(
      /^received \d+ bytes in [\d.]+ s: (\d+) bytes a second/m,
    ),
  };
}

/** What holding a stream (`hold`) printed, for the record. */
export function holdRecord(output) {
  const [, echoes, sessions, furtherGrants] =
    /^echoes: (\d+), sessions started: (\d+), further grants: (\d+)$/m.exec(
      output,
    ) ?? [];
  const number = (found) => (found === undefined ? undefined : Number(found));
  return {
    echoes: number(echoes),
    sessions: number(sessions),
    furtherGrants: number(furtherGrants),
  };
}

/** The speed that a run on the owner's own machine requires (#88): each way, and the echo. */
const LEAST_RATE = 40_000_000;
const LONGEST_ECHO_MS = 50;

/**
 * Why the rate and the echo's delay that the Rust example recorded fall short, when
 * `enforced`: on the owner's machine, with the switch. On CI they are recorded only.
 */
export function speedProblems(record, enforced) {
  if (!enforced) return [];
  const problems = [];
  for (const [way, rate] of [
    ["sent", record.sentBytesPerSecond],
    ["received", record.receivedBytesPerSecond],
  ]) {
    if (rate === undefined) problems.push(`${way} no rate was recorded`);
    else if (rate < LEAST_RATE)
      problems.push(
        `${way} ${rate} bytes a second, and at least ${LEAST_RATE} are required`,
      );
  }
  if (record.echoDelayMs === undefined)
    problems.push("no echo delay was recorded");
  else if (record.echoDelayMs >= LONGEST_ECHO_MS)
    problems.push(
      `the echo's median was ${record.echoDelayMs} ms, and under ${LONGEST_ECHO_MS} ms is required`,
    );
  return problems;
}

/**
 * The public half of a tunnel's encryption key, an X25519 one, as a JWK's `x` has it,
 * from the private half in base64, as the device keeps it.
 */
export function publicKeyOf(privateKey) {
  // PKCS #8's wrapping of a raw X25519 key (RFC 8410).
  const prefix = Buffer.from("302e020100300506032b656e04220420", "hex");
  const key = createPrivateKey({
    key: Buffer.concat([prefix, Buffer.from(privateKey, "base64")]),
    format: "der",
    type: "pkcs8",
  });
  return createPublicKey(key).export({ format: "jwk" }).x;
}

/**
 * How far ahead of this machine's clock another machine's may be, as one run reads the
 * time in another's name.
 */
export const CLOCK_SKEW = 5 * 60_000;

/**
 * How long a run waits for another run's tunnel to go before it gives up. It is within
 * the run's job's time: the full list's is held to it in scripts/repository.test.mjs.
 */
export const GIVE_WAY = 10 * 60_000;

/**
 * Removes the tunnels that earlier runs left under the run's user, and waits until no
 * other run's tunnel is there. Runs share the user: each merge to `main` starts one on CI,
 * and a person starts others from a machine. A run that removed every tunnel it found
 * ended a live run's sessions (#118). A tunnel's name says when its run started (`run-`
 * and the time in base 36, as `runName` gives it): one that started longer ago than
 * `longestRun`, the longest a run takes, was left by a run that stopped mid-way. The run
 * gives up once it has waited `giveUpAfter`, within its job's time, and is named once it
 * has room, which `makeRoom` gives back: `<kind>-<now>`.
 */
export async function makeRoom({
  kind,
  tunnels,
  remove,
  longestRun,
  giveUpAfter,
  log,
  listEvery = 30_000,
  now = Date.now,
  wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
}) {
  const since = now();
  const told = new Set();
  let failed = new Set();
  for (;;) {
    const live = [];
    const failing = new Set();
    for (const name of await tunnels()) {
      const age = now() - startedAt(name);
      // A name that says no time, or one far to come, is somebody else's, as before.
      if (age >= -CLOCK_SKEW && age <= longestRun) {
        live.push({ name, age });
        continue;
      }
      log(`removing ${name}, which an earlier run left`);
      try {
        await remove(name);
      } catch (error) {
        // Another run may have removed it first: the list says, once more.
        if (failed.has(name)) throw error;
        failing.add(name);
      }
    }
    if (failing.size > 0) {
      failed = failing;
      continue;
    }
    if (live.length === 0) return runName(kind, now());
    for (const { name, age } of live.filter(({ name }) => !told.has(name))) {
      told.add(name);
      const minutes = Math.max(0, Math.round(age / 60_000));
      log(
        `waiting for ${name}, another run's, which started ${minutes} minutes ago`,
      );
    }
    if (now() - since >= giveUpAfter)
      throw new Error(heldBy(live, giveUpAfter));
    await wait(listEvery);
  }
}

/** Why a run gave up, having waited `waited` for the runs of the tunnels `live`. */
function heldBy(live, waited) {
  const names = live.map(({ name }) => name);
  const remove =
    names.length === 1
      ? `\`zae-tunnel delete ${names[0]}\` frees the user`
      : "`zae-tunnel delete` with each name frees the user";
  const verb = names.length === 1 ? "is" : "are";
  const minutes = Math.round(waited / 60_000);
  return `${names.join(", ")}, another run's, ${verb} still there after ${minutes} minutes: once that run is over, or if none is, ${remove}`;
}

/** The name of a run's tunnel: what the run is, and when it started. */
export function runName(kind, started = Date.now()) {
  return `${kind}-${started.toString(36)}`;
}

/** When the run of a tunnel that `runName` named started, in Unix milliseconds. */
function startedAt(name) {
  const time = /^[a-z]+-([0-9a-z]+)$/.exec(name)?.[1];
  return time === undefined ? NaN : parseInt(time, 36);
}

/** The systems the examples run on, by Node's names for them. */
const SYSTEMS = { linux: "linux", win32: "windows", darwin: "macos" };

/**
 * The test user that a run on `platform` signs in as: its system's own, which the test
 * deployment holds and names in its outputs (infra/deployments.ts), so that runs on
 * Linux, Windows and macOS go at once, as a release runs them. Two runs of one system,
 * as `main`'s and a release's, share a user: the later one waits for the earlier one's
 * tunnels (`makeRoom`). Each sign-in of a run sets the password just before it, so the
 * other run's set refuses one of its sign-ins only when it lands between that sign-in's
 * set and its post: the page refuses it as the wrong password
 * (docs/research/2026-12-09-managed-login-refuses-a-wrong-password.md), and the sign-in
 * is tried again with a fresh one (`withFreshPassword` in ./sign-in.mjs).
 */
export function examplesUser(outputs, platform = process.platform) {
  const system = SYSTEMS[platform];
  if (!system)
    throw new Error(
      `the examples run on ${Object.values(SYSTEMS)
        .join(", ")
        .replace(/, (?=[^,]*$)/, " or ")}, and this is ${platform}`,
    );
  const key = `ExamplesUser${system[0].toUpperCase()}${system.slice(1)}`;
  if (!outputs[key])
    throw new Error(
      `the test deployment has no output ${key}: deploy it from this commit first`,
    );
  return outputs[key];
}

/** The names of the tunnels that `zae-tunnel list BROKER --json` lists. */
export function tunnelNames(output) {
  return JSON.parse(output).tunnels.map((tunnel) => tunnel.name);
}

/** Why the count of the sessions a run started is wrong, or nothing. */
export function sessionsProblem(started, expected) {
  if (started === expected) return undefined;
  return `the run started ${started} sessions, and ${expected} were expected`;
}

/**
 * What is to be undone, last first. Each step runs whether or not one before it failed,
 * and the first failure is thrown at the end.
 */
export class Teardown {
  #steps = [];
  #done;

  add(name, step) {
    this.#steps.push({ name, step });
  }

  /** Runs every step once; a second call waits for the first. */
  run(log = console.error) {
    this.#done ??= (async () => {
      const failures = [];
      for (const { name, step } of this.#steps.reverse()) {
        log(name);
        try {
          await step();
        } catch (error) {
          log(`${name} failed: ${error.message}`);
          failures.push(error);
        }
      }
      if (failures.length > 0) throw failures[0];
    })();
    return this.#done;
  }
}

/** The environment of a program under test: nothing of AWS's credentials. */
export function withoutAws(environment, more = {}) {
  const kept = Object.entries(environment).filter(
    ([name]) => !/^AWS_/i.test(name),
  );
  return { ...Object.fromEntries(kept), ...more };
}

/**
 * How every program is started: in a process group of its own, outside Windows, so that
 * a Ctrl+C or a cancelled job's signal to the run's group stops the run alone, and the
 * run's teardown, which starts programs too, can finish. The teardown stops each one.
 */
const own = { detached: process.platform !== "win32", windowsHide: true };

/** The programs that `run` and `start` started and that still run, each to be stopped. */
const running = new Set();

/** Whether the run is stopping, so that nothing more is started. */
let stopping = false;

/**
 * From now on, `run` and `start` start nothing, but what the teardown runs (`undoing`):
 * the run is stopping.
 */
export function refuseNew() {
  stopping = true;
}

/** Stops every program that `run` and `start` started. */
export async function stopAll() {
  await Promise.all([...running].map((stop) => stop()));
}

/**
 * Sends SIGTERM to a program and to the children it started, which are in its process
 * group, outside Windows: a child that outlives it, or that is stopped as `asleep`
 * stops its client, is ended too, and so leaves no session behind. A stopped one takes
 * the signal once it is continued.
 */
function terminate(child) {
  if (!own.detached) {
    if (child.exitCode === null && child.signalCode === null) child.kill();
    return;
  }
  for (const signal of ["SIGTERM", "SIGCONT"]) {
    try {
      process.kill(-child.pid, signal);
    } catch {
      // The group is gone.
    }
  }
}

/** Starts a program, and keeps how to stop it until it has ended, output and all. */
function spawnKept(name, program, args, { undoing = false, ...options }) {
  if (stopping && !undoing) {
    throw new Error(`the run is stopping: ${name} is not started`);
  }
  const child = spawn(program, args, { ...own, ...options });
  const closed = new Promise((resolve) => {
    child.on("error", resolve);
    child.on("close", () => resolve());
  });
  const stop = async () => {
    // Its children too, which may have outlived it and hold its output open.
    terminate(child);
    await closed;
  };
  child.stopKept = stop;
  running.add(stop);
  closed.then(() => running.delete(stop));
  return child;
}

/**
 * Runs a program to its end, and returns what it printed. It fails with what it printed
 * when it exits with other than 0: its standard error, then its standard output. It is
 * stopped once `signal` is aborted, as after its `timeout`.
 */
export function run(
  program,
  args,
  { env, input, timeout = 120_000, undoing, signal: stopping } = {},
) {
  return new Promise((resolve, reject) => {
    const name = `${program} ${args[0] ?? ""}`;
    const child = spawnKept(name, program, args, {
      undoing,
      env,
      stdio: "pipe",
    });
    // Not spawn's own timeout, which signals the program alone.
    const timer = setTimeout(() => child.stopKept(), timeout);
    const stop = () => child.stopKept();
    if (stopping?.aborted) stop();
    else stopping?.addEventListener("abort", stop, { once: true });
    const out = [];
    const err = [];
    child.stdout.on("data", (data) => out.push(data));
    child.stderr.on("data", (data) => err.push(data));
    child.on("error", reject);
    child.on("close", (code, signal) => {
      clearTimeout(timer);
      stopping?.removeEventListener("abort", stop);
      const stdout = Buffer.concat(out).toString();
      const stderr = Buffer.concat(err).toString();
      if (code === 0) return resolve({ stdout, stderr });
      const why = signal ? `was stopped by ${signal}` : `exited with ${code}`;
      const printed = [stderr.trim(), stdout.trim()].join("\n");
      reject(new Error(`${name} ${why}: ${printed}`));
    });
    child.stdin.end(input);
  });
}

/**
 * Starts a program that runs until it is stopped. Each line it prints is handed to `log`
 * and kept, and `line(pattern)` waits for one that matches. With `stdin`, `write` gives
 * it a line and `end` ends its standard input. `exit` is its exit code, or its signal.
 * The teardown starts one with `undoing`, as it runs one.
 */
export function start(
  name,
  program,
  args,
  { env, log = console.error, stdin = false, undoing = false } = {},
) {
  const child = spawnKept(name, program, args, {
    env,
    undoing,
    stdio: [stdin ? "pipe" : "ignore", "pipe", "pipe"],
  });
  const lines = [];
  const waiting = new Set();
  let ended;
  const exited = new Promise((resolve) => {
    child.on("error", (error) => {
      ended = error.message;
      resolve(error.message);
    });
    // Not `exit`, which can come before the last of what it printed is read.
    child.on("close", (code, signal) => {
      ended = `it exited with ${signal ?? code}`;
      resolve(signal ?? code);
    });
  });
  for (const stream of [child.stdout, child.stderr]) {
    createInterface({ input: stream }).on("line", (line) => {
      log(`${name}: ${line}`);
      lines.push(line);
      for (const wait of waiting) wait();
    });
  }
  const started = {
    lines,
    exit: exited,
    get running() {
      return ended === undefined;
    },
    write(text) {
      child.stdin.write(text);
    },
    end() {
      child.stdin.end();
    },
    line(pattern, timeout = 120_000) {
      return new Promise((resolve, reject) => {
        const check = () => {
          const found = lines.find((line) => pattern.test(line));
          if (found !== undefined) finish(() => resolve(found));
          else if (ended !== undefined)
            finish(() =>
              reject(new Error(`${name} printed no line ${pattern}: ${ended}`)),
            );
        };
        const timer = setTimeout(
          () =>
            finish(() =>
              reject(
                new Error(
                  `${name} printed no line ${pattern} in ${timeout / 1000} s`,
                ),
              ),
            ),
          timeout,
        );
        const finish = (then) => {
          clearTimeout(timer);
          waiting.delete(check);
          then();
        };
        waiting.add(check);
        exited.then(check);
        check();
      });
    },
    async stop() {
      await child.stopKept();
      await exited;
    },
  };
  return started;
}

/** Whether something on this machine sends back what it gets, at `port`. */
export function answersEcho(port, timeout = 10_000) {
  return new Promise((resolve) => {
    const sent = Buffer.from("are you there?\n");
    const socket = new Socket();
    let got = Buffer.alloc(0);
    const done = (answered) => {
      socket.destroy();
      resolve(answered);
    };
    socket.setTimeout(timeout, () => done(false));
    socket.on("error", () => done(false));
    socket.on("data", (data) => {
      got = Buffer.concat([got, data]);
      if (got.length >= sent.length) done(got.equals(sent));
    });
    socket.connect(port, "127.0.0.1", () => socket.write(sent));
  });
}
