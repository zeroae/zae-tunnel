#!/usr/bin/env node
// The examples against the test deployment (.github/workflows/examples.yml): the short
// subset, which every merge to `main` runs after its deploy and which can be started by
// hand on Windows and macOS, or the full list (`--full`, ./full.mjs), which runs every
// week and on request, on Linux.
//
//   node scripts/examples/run.mjs [--full [--only <check>,...] [--enforce-speed]] [--release] <folder>
//
// The folder holds `zae-tunnel`, `zae-tunnel-test-app` and `zae-tunnel-rust-example`,
// built for this machine. The subset also needs three folders. `python` holds the
// installed Python package (scripts/build-python.sh). `node-example` holds the Node
// example and the npm package (examples/node/bundle.mjs). `browser-example` holds the
// browser page, the package's browser build and Playwright (examples/browser/bundle.mjs).
// The subset uses Chromium from Playwright's cache. AWS's
// command line is signed in as the role the workflow assumes, or as a person of the
// account by hand. The run:
//
// 1. signs in as its system's test user on the hosted page, with a password it sets for
//    that sign-in alone, just before it, as the browser example's sign-in does later:
//    each system has a user of its own, so that runs on Linux, Windows and macOS go at
//    once, and two runs of one system that overlap refuse none of each other's sign-ins
//    but one whose set the other's beats, which is tried again (`examplesUser`,
//    `withFreshPassword` in ./sign-in.mjs, and how the page refuses a wrong password:
//    docs/research/2026-12-09-managed-login-refuses-a-wrong-password.md);
// 2. removes any tunnel that an earlier run left, as one that was stopped mid-way, and
//    waits for another run that goes on: runs of one system share its user
//    (`makeRoom`). A release's run (`--release`) waits as long as that run can take,
//    since it shares no concurrency group with `main`'s runs
//    (.github/workflows/examples.yml, and `RELEASE_GIVE_WAY` in ./full.mjs);
// 3. registers a fresh tunnel, with the agent as an ordinary process here, and adds
//    services at the test app's parts;
// 4. runs the Rust example's short subset; the Python example (examples/python), which
//    listens and connects under asyncio; the command line's example: `zae-tunnel
//    connect` and an unmodified `curl` through its port; the Node example, which
//    listens and connects through the npm package, with tokens from `zae-tunnel auth
//    token`; and the browser example, whose page
//    in headless Chromium signs in on the hosted page, holds a WebSocket and moves
//    100 MB each way through `fetch`, at http://localhost:8080, which the test
//    deployment lists; or the full list's checks;
// 5. removes the tunnel, also when a check failed, and checks that nothing is left: no
//    tunnel, no managed node and no live session;
// 6. counts the sessions it started from what AWS lists, and fails when the number is
//    not the expected one.
//
// The rate and the echo's delay are printed and added to the run's summary, and not
// enforced, unless `--enforce-speed` asks for that, as the owner's own machine does
// before a release. A failed check or step makes it exit with 1. `--only` runs some of
// the full list's checks, for one who works on them.
import {
  appendFileSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import {
  freshPassword,
  nodeKnown,
  sessions,
  stackOutputs,
  startSessionOutside,
  terminateSession,
} from "./aws.mjs";
import {
  checksOf,
  LONGEST_RUN,
  MORE_SERVICES,
  options,
  runFull,
} from "./full.mjs";
import {
  answersEcho,
  content,
  examplesUser,
  makeRoom,
  refuseNew,
  report,
  run,
  sessionsProblem,
  sha256,
  start,
  stopAll,
  subsetRecord,
  Teardown,
  testAppPorts,
  tunnelNames,
  withoutAws,
} from "./parts.mjs";
import {
  codeOnPage,
  signInOnPage,
  signOut,
  withFreshPassword,
} from "./sign-in.mjs";

const STACK = "zae-tunnel-test";

/** What the Rust example, `curl` and the Node example move each way. */
const RUST_BYTES = 8 << 20;
const CURL_BYTES = 4 << 20;
const NODE_BYTES = 4 << 20;

/** What the browser example's page moves each way: 100 MB. */
const BROWSER_BYTES = 100 << 20;

/**
 * One session for the Rust example's subset, one for the Python example, one for the
 * command line's port, one for the Node example's port and stream, and one for the
 * browser example's tab.
 */
const SUBSET_SESSIONS = 5;

const PYTHON_EXAMPLE = fileURLToPath(
  new URL("../../examples/python/example.py", import.meta.url),
);

/** How long AWS may take to list what the run did, or to forget a node. */
const SETTLING = 120_000;

const log = (line) => console.error(line);
const record = {};

async function main(argv) {
  const { folder, full, enforceSpeed, only, giveWay } = options(argv);
  const checks = full ? checksOf(only) : [];
  const expected = full
    ? checks.reduce((sum, check) => sum + check.sessions, 0)
    : SUBSET_SESSIONS;
  record.list = full
    ? `the full list${only ? `: ${only.join(", ")}` : ""}`
    : "the short subset";
  record.speedEnforced = enforceSpeed;
  const exe = process.platform === "win32" ? ".exe" : "";
  const program = (name) => join(folder, `${name}${exe}`);
  const work = mkdtempSync(join(tmpdir(), "zae-tunnel-examples-"));
  const me = join(work, "me");
  const device = join(work, "device");
  // A browser that is never there: the run signs in on the page itself.
  const browser = join(work, "no-browser");
  const env = (folder) =>
    withoutAws(process.env, {
      ZAE_TUNNEL_CONFIG_DIR: folder,
      ZAE_TUNNEL_BROWSER: browser,
    });
  // With this run's programs first on the PATH, under the name it has here, which is
  // `Path` on Windows: the Node example asks `zae-tunnel` for its tokens.
  const withPrograms = (environment) => {
    const named = Object.keys(environment).find(
      (name) => name.toUpperCase() === "PATH",
    );
    const path = [folder, environment[named]].filter(Boolean).join(delimiter);
    return { ...environment, [named ?? "PATH"]: path };
  };
  const zae = (folder, ...args) =>
    run(program("zae-tunnel"), args, { env: env(folder) });
  // What the teardown runs, which a run that is stopping still lets start.
  const undo = (folder, ...args) =>
    run(program("zae-tunnel"), args, { env: env(folder), undoing: true });

  const teardown = new Teardown();
  teardown.add("removing the run's folder", () =>
    rmSync(work, { recursive: true, force: true }),
  );
  // Last of all, any program that a step left running.
  teardown.add("stopping the programs still running", stopAll);
  const stopped = (signal) => {
    log(`stopped by ${signal}: removing what the run made`);
    // What main goes on with meanwhile starts nothing, and what it started is stopped.
    refuseNew();
    stopAll()
      .then(() => teardown.run(log))
      .finally(() => process.exit(1));
  };
  process.once("SIGINT", stopped);
  process.once("SIGTERM", stopped);

  const failures = [];
  const check = async (name, body) => {
    try {
      await body();
      log(`ok: ${name}`);
    } catch (error) {
      log(`FAILED: ${name}: ${error.message}`);
      failures.push(name);
    }
  };

  try {
    const outputs = await stackOutputs(STACK);
    const broker = outputs.BrokerUrl;
    log(`the broker: ${broker}`);

    // 1. Sign in, as this system's own user.
    const user = examplesUser(outputs);
    log(`signing in as ${user}`);
    const fresh = () => freshPassword(outputs.ExamplesUserPoolId, user);
    const signingIn = start(
      "sign-in",
      program("zae-tunnel"),
      ["auth", "login", broker],
      {
        env: env(me),
        log: (line) =>
          log(
            line.replace(/([?&](code|state|code_challenge)=)[^&\s]+/g, "$1…"),
          ),
      },
    );
    const address = await signingIn.line(/^https:\/\//, 30_000);
    await withFreshPassword(fresh, (set) => signInOnPage(address, user, set), {
      log,
    });
    await signingIn.line(/^Signed in to /, 30_000);
    await signingIn.stop();
    teardown.add("signing out", () =>
      signOut(program("zae-tunnel"), broker, { env: env(me), log }),
    );

    // 2. What an earlier run left, and another run that goes on. The run is named once
    // it has room.
    const tunnels = async () =>
      tunnelNames((await undo(me, "list", broker, "--json")).stdout);
    const name = await makeRoom({
      kind: "run",
      tunnels,
      remove: (left) => zae(me, "delete", `${broker}/${left}`),
      longestRun: LONGEST_RUN,
      giveUpAfter: giveWay,
      log,
    });

    // 3. A fresh tunnel, and the test app behind it.
    const app = start("test-app", program("zae-tunnel-test-app"), [], { log });
    teardown.add("stopping the test app", () => app.stop());
    await app.line(/^http /, 30_000);
    const ports = testAppPorts(app.lines);

    const code = (await zae(me, "create", `${broker}/${name}`)).stdout.trim();
    teardown.add(`removing ${name}`, async () => {
      if ((await tunnels()).includes(name))
        await undo(me, "delete", `${broker}/${name}`);
      if ((await tunnels()).includes(name))
        throw new Error(`${name} is still listed`);
    });
    await run(program("zae-tunnel"), ["create"], {
      env: env(device),
      input: `${code}\n`,
    });
    const registration = readdirSync(join(device, "tunnels")).map((id) =>
      JSON.parse(
        readFileSync(join(device, "tunnels", id, "registration.json"), "utf8"),
      ),
    )[0];
    const node = registration.instance_id;
    const since = new Date(Date.now() - 60_000);
    log(`registered ${name} as node ${node}`);
    for (const service of ["echo", "sink", "source", "http"]) {
      await zae(
        device,
        "service",
        "add",
        name,
        service,
        String(ports[service]),
      );
    }
    for (const service of full ? MORE_SERVICES : []) {
      await zae(device, "service", "add", name, service, String(ports.echo));
    }
    const agent = start("agent", program("zae-tunnel"), ["agent", "run"], {
      env: env(device),
      log,
    });
    teardown.add("stopping the agent", () => agent.stop());
    await agent.line(new RegExp(`^${name}: online$`), 120_000);

    const appAnswers = async () => {
      if (!app.running || !(await answersEcho(ports.echo))) {
        throw new Error("the test app does not answer");
      }
    };

    // 4. The examples.
    if (full) {
      const rust = program("zae-tunnel-rust-example");
      await appAnswers();
      await runFull(
        {
          broker,
          tunnel: name,
          node,
          since,
          registration,
          document: outputs.SessionDocument,
          work,
          record,
          enforceSpeed,
          log,
          check,
          onDevice: (...args) => zae(device, ...args),
          agentLines: () => agent.lines,
          sessions,
          terminateSession,
          startSessionOutside,
          rust: async (args, { timeout = 300_000, signal } = {}) => {
            const { stdout } = await run(rust, args, {
              env: env(me),
              timeout,
              signal,
            });
            log(stdout.trim());
            return stdout;
          },
          startRust: (label, args, { stdin = false } = {}) =>
            start(label, rust, args, { env: env(me), log, stdin }),
        },
        checks,
      );
    }
    if (!full)
      await check("the Rust example's short subset", async () => {
        await appAnswers();
        const { stdout } = await run(
          program("zae-tunnel-rust-example"),
          [
            "subset",
            broker,
            name,
            "echo",
            "sink",
            "source",
            String(RUST_BYTES),
          ],
          { env: env(me), timeout: 300_000 },
        );
        log(stdout.trim());
        Object.assign(record, subsetRecord(stdout));
      });

    if (!full)
      await check(
        "the Python example: listen and connect under asyncio",
        async () => {
          await appAnswers();
          const python = process.platform === "win32" ? "python" : "python3";
          const { stdout } = await run(
            python,
            [PYTHON_EXAMPLE, broker, name, "echo"],
            {
              env: { ...env(me), PYTHONPATH: join(folder, "python") },
              timeout: 120_000,
            },
          );
          log(stdout.trim());
        },
      );

    if (!full)
      await check(
        "the command line's example: `zae-tunnel connect` and `curl`",
        async () => {
          await appAnswers();
          const port = start(
            "connect",
            program("zae-tunnel"),
            ["connect", `${broker}/${name}`, "http"],
            {
              env: env(me),
              log,
            },
          );
          try {
            // A line for each port: its address, and the service it leads to.
            const listening = await port.line(
              /^127\.0\.0\.1:\d+ {2}http$/,
              30_000,
            );
            const at = `http://${listening.split(" ")[0]}`;
            const expected = content(CURL_BYTES);
            const curl = (...args) =>
              run("curl", [
                "--fail",
                "--silent",
                "--show-error",
                "--max-time",
                "120",
                ...args,
              ]);

            const file = join(work, "source");
            const began = Date.now();
            await curl("--output", file, `${at}/source/${CURL_BYTES}`);
            record.curlReceivedBytesPerSecond = Math.round(
              CURL_BYTES / ((Date.now() - began) / 1000),
            );
            if (sha256(readFileSync(file)) !== sha256(expected)) {
              throw new Error(
                "what curl received is not the test app's content",
              );
            }
            const { stdout } = await curl(
              "--data-binary",
              `@${file}`,
              `${at}/sink`,
            );
            if (stdout !== report(expected)) {
              throw new Error(
                `the test app's sink reported ${JSON.stringify(stdout)}`,
              );
            }
          } finally {
            await port.stop();
          }
        },
      );

    if (!full)
      await check(
        "the Node example: `Client.listen` and `Client.connect`",
        async () => {
          await appAnswers();
          const { stdout } = await run(
            process.execPath,
            [
              join(folder, "node-example", "main.mjs"),
              broker,
              name,
              "echo",
              String(NODE_BYTES),
            ],
            { env: withPrograms(env(me)), timeout: 300_000 },
          );
          log(stdout.trim());
        },
      );

    if (!full)
      await check(
        "the browser example: a page calls `fetch` and holds a `WebSocket`",
        async () => {
          await appAnswers();
          const { runInBrowser } = await import(
            pathToFileURL(join(folder, "browser-example", "run.mjs")).href
          );
          const result = await runInBrowser({
            broker,
            tunnel: name,
            service: "http",
            bytes: BROWSER_BYTES,
            // The page's sign-in, as a person on the hosted page does.
            signIn: (address) =>
              withFreshPassword(
                fresh,
                (set) => codeOnPage(address, user, set),
                { log },
              ),
            log,
          });
          record.browserReceivedBytesPerSecond = result.receivedBytesPerSecond;
          record.browserSentBytesPerSecond = result.sentBytesPerSecond;
          if (!result.ok) {
            throw new Error(
              `the page found: ${result.lines.slice(-1)[0] ?? "nothing"}`,
            );
          }
        },
      );

    // 5. Nothing is left. Removing the tunnel checks that it is no longer listed.
    await check(
      "nothing is left: no tunnel, no managed node and no live session",
      async () => {
        await teardown.run(log);
        const left = await settled(async () => {
          const problems = [];
          if (await nodeKnown(node))
            problems.push(`AWS still knows the node ${node}`);
          const live = await sessions(node, since, "Active");
          if (live.length > 0)
            problems.push(`sessions are live: ${live.join(", ")}`);
          return problems;
        });
        if (left.length > 0) throw new Error(left.join("; "));
      },
    );

    // 6. The sessions it started.
    await check(`the run started ${expected} sessions`, async () => {
      let started = 0;
      await settled(async () => {
        const ids = new Set([
          ...(await sessions(node, since, "Active")),
          ...(await sessions(node, since, "History")),
        ]);
        started = ids.size;
        return started < expected ? ["not all are listed yet"] : [];
      });
      record.sessions = started;
      const problem = sessionsProblem(started, expected);
      if (problem) throw new Error(problem);
    });
  } catch (error) {
    log(`FAILED: ${error.message}`);
    failures.push(error.message);
  } finally {
    // Once more where a step failed before the check of what is left: it runs once.
    const undone = await teardown.run(log).then(
      () => true,
      () => false,
    );
    if (!undone && failures.length === 0)
      failures.push("removing what the run made");
  }

  // What the record holds is not enforced.
  summarize(failures);
  return failures.length === 0 ? 0 : 1;
}

/** Asks again until `problems` finds none, or AWS has had time to settle. */
async function settled(problems) {
  const until = Date.now() + SETTLING;
  for (;;) {
    const found = await problems();
    if (found.length === 0 || Date.now() > until) return found;
    await new Promise((resolve) => setTimeout(resolve, 5_000));
  }
}

function summarize(failures) {
  const rows = [
    ["Speed enforced", record.speedEnforced ? "yes" : "no"],
    ["Sessions started (AWS's list)", record.sessions],
    ["Rust: echo delay, median during the transfers (ms)", record.echoDelayMs],
    ["Rust: sent (bytes a second)", record.sentBytesPerSecond],
    ["Rust: received (bytes a second)", record.receivedBytesPerSecond],
    ["curl: received (bytes a second)", record.curlReceivedBytesPerSecond],
    [
      "Browser: received through fetch (bytes a second)",
      record.browserReceivedBytesPerSecond,
    ],
    [
      "Browser: sent through fetch (bytes a second)",
      record.browserSentBytesPerSecond,
    ],
    ["Rust: further grants while a stream was held", record.furtherGrants],
  ];
  const lines = [
    `### ${record.list[0].toUpperCase()}${record.list.slice(1)} on ${process.platform}: ${failures.length === 0 ? "passed" : "failed"}`,
    "",
    ...failures.map((failure) => `- failed: ${failure}`),
    "",
    `| Recorded${record.speedEnforced ? "" : ", not enforced"} | |`,
    "| --- | --: |",
    ...rows.map(([name, value]) => `| ${name} | ${value ?? "–"} |`),
    "",
  ];
  console.log(lines.join("\n"));
  if (process.env.GITHUB_STEP_SUMMARY) {
    appendFileSync(process.env.GITHUB_STEP_SUMMARY, lines.join("\n"));
  }
}

process.exitCode = await main(process.argv.slice(2)).catch((error) => {
  log(error.message);
  return 1;
});
