// The parts of the run that need no deployment: the test app's content, what the
// programs print, the count of sessions, and a teardown that runs to its end.
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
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

/** The tunnels that `zae-tunnel tunnels` lists: each name is at the start of a line. */
export function tunnelNames(output) {
  if (output.trim() === "You have no tunnels.") return [];
  return output
    .split("\n")
    .filter((line) => line !== "" && !/^\s/.test(line))
    .map((line) => line.trim());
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

/**
 * Runs a program to its end, and returns what it printed. It fails with what it printed
 * on its standard error when it exits with other than 0.
 */
export function run(program, args, { env, input, timeout = 120_000 } = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(program, args, { ...own, env, stdio: "pipe", timeout });
    const out = [];
    const err = [];
    child.stdout.on("data", (data) => out.push(data));
    child.stderr.on("data", (data) => err.push(data));
    child.on("error", reject);
    child.on("close", (code, signal) => {
      const stdout = Buffer.concat(out).toString();
      const stderr = Buffer.concat(err).toString();
      if (code === 0) return resolve({ stdout, stderr });
      const why = signal ? `was stopped by ${signal}` : `exited with ${code}`;
      reject(new Error(`${program} ${args[0] ?? ""} ${why}: ${stderr.trim()}`));
    });
    child.stdin.end(input);
  });
}

/** The programs that `start` started and that still run. */
const running = new Set();

/** Stops every program that `start` started. */
export async function stopAll() {
  await Promise.all([...running].map((program) => program.stop()));
}

/**
 * Starts a program that runs until it is stopped. Each line it prints is handed to `log`
 * and kept, and `line(pattern)` waits for one that matches.
 */
export function start(name, program, args, { env, log = console.error } = {}) {
  const child = spawn(program, args, {
    ...own,
    env,
    stdio: ["ignore", "pipe", "pipe"],
  });
  const lines = [];
  const waiting = new Set();
  let ended;
  const exited = new Promise((resolve) => {
    child.on("error", (error) => {
      ended = error.message;
      resolve();
    });
    child.on("exit", (code, signal) => {
      ended = `it exited with ${signal ?? code}`;
      resolve();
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
    get running() {
      return ended === undefined;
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
      if (ended === undefined) child.kill();
      await exited;
    },
  };
  running.add(started);
  exited.then(() => running.delete(started));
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
