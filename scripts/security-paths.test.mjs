// scripts/ci/security-paths.sh: changed paths in, the security controls they touch
// out, which is how foresight:review decides whether its Security reviewer runs.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { join } from "node:path";
import { test } from "node:test";

const root = join(import.meta.dirname, "..");
const script = join(root, "scripts/ci/security-paths.sh");
// Runs a command with the paths on stdin, each on a line, or with `input` as it is.
const run = (args, { paths = [], input } = {}) =>
  spawnSync("bash", [script, ...args], {
    cwd: root,
    encoding: "utf8",
    input: input ?? paths.map((path) => `${path}\n`).join(""),
  });
const lines = (text) => text.split("\n").filter(Boolean);

const LIST = [
  "access-decisions",
  "grants",
  "sign-in",
  "plain-access",
  "node-credentials",
  "iam",
];

// What each path of a control prints: every file the table names, and a file under each
// of its folders. A row that fails names a control the table misses or puts elsewhere.
const PATHS = [
  ["crates/zae-tunnel-types/Cargo.toml", "sign-in"],
  ["crates/zae-tunnel-client/src/http.rs", "sign-in"],
  ["crates/zae-tunnel-native/src/https.rs", "sign-in"],
  ["crates/zae-tunnel-client/src/iam.rs", "sign-in iam"],
  ["crates/zae-tunnel-client/src/caller.rs", "sign-in"],
  ["crates/zae-tunnel-client/src/lib.rs", "sign-in"],
  ["crates/zae-tunnel-client/src/shared.rs", "sign-in"],
  ["crates/zae-tunnel-client/src/session.rs", "sign-in"],
  ["crates/zae-tunnel/src/auth.rs", "sign-in"],
  ["crates/zae-tunnel/src/main.rs", "sign-in"],
  ["crates/zae-tunnel/src/agent/listening.rs", "sign-in"],
  ["crates/zae-tunnel-types/src/oidc.rs", "sign-in"],
  ["crates/zae-tunnel-types/src/entra.rs", "sign-in"],
  ["crates/zae-tunnel-client/Cargo.toml", "iam"],
  ["crates/zae-tunnel/Cargo.toml", "iam"],
  ["crates/zae-tunnel-broker/src/lib.rs", "access-decisions sign-in"],
  ["crates/zae-tunnel-broker/src/caller.rs", "access-decisions sign-in"],
  ["crates/zae-tunnel-broker/src/sessions.rs", "access-decisions grants"],
  ["crates/zae-tunnel-broker/src/tunnels.rs", "access-decisions"],
  ["crates/zae-tunnel-broker/src/reports.rs", "access-decisions"],
  ["crates/zae-tunnel-types/src/record.rs", "access-decisions"],
  ["crates/zae-tunnel-broker/src/asked.rs", "access-decisions"],
  ["crates/zae-tunnel-types/src/asked.rs", "access-decisions"],
  ["crates/zae-tunnel-agent/src/asked.rs", "access-decisions plain-access"],

  ["crates/zae-tunnel-grant/src/lib.rs", "grants"],
  ["crates/zae-tunnel-grant/Cargo.toml", "grants"],
  ["crates/zae-tunnel-broker/src/grant_keys.rs", "grants"],
  ["crates/zae-tunnel-broker/Cargo.toml", "grants"],
  ["crates/zae-tunnel-core/src/tunnel.rs", "grants"],
  ["crates/zae-tunnel-core/src/tunnel/agent.rs", "grants"],
  ["crates/zae-tunnel-core/src/tunnel/noise.rs", "grants"],
  ["crates/zae-tunnel-core/src/tunnel/reserved.rs", "grants"],
  ["crates/zae-tunnel-core/src/tunnel/streams.rs", "grants"],
  ["crates/zae-tunnel-core/Cargo.toml", "grants"],
  ["crates/zae-tunnel-agent/src/remote.rs", "grants node-credentials"],

  ["crates/zae-tunnel-client/src/sign_in/store.rs", "sign-in"],
  ["packages/zae-tunnel/src/sign-in.ts", "sign-in"],
  ["packages/zae-tunnel/src/broker.ts", "sign-in"],
  ["packages/zae-tunnel/src/entra-page.ts", "sign-in"],
  ["packages/zae-tunnel/src/github-page.ts", "sign-in"],
  ["packages/zae-tunnel/src/oidc-page.ts", "sign-in"],
  ["packages/zae-tunnel/src/page-provider.ts", "sign-in"],
  ["packages/zae-tunnel/src/page-token.ts", "sign-in"],
  ["packages/zae-tunnel-cdk/src/broker.ts", "sign-in iam"],
  ["crates/zae-tunnel/src/name.rs", "sign-in"],
  ["crates/zae-tunnel-native/src/confirm.rs", "sign-in"],

  ["crates/zae-tunnel-agent/src/services.rs", "access-decisions plain-access"],
  ["crates/zae-tunnel-agent/src/plain.rs", "plain-access"],
  ["crates/zae-tunnel-agent/src/server.rs", "plain-access"],
  ["crates/zae-tunnel/src/service.rs", "plain-access"],
  ["crates/zae-tunnel-core/src/arrival.rs", "plain-access"],
  ["crates/zae-tunnel-native/src/plain.rs", "plain-access"],

  ["crates/zae-tunnel-agent/src/key.rs", "node-credentials"],
  ["crates/zae-tunnel-agent/src/sign.rs", "node-credentials"],
  ["crates/zae-tunnel-agent/src/node.rs", "node-credentials"],
  ["crates/zae-tunnel-agent/src/register.rs", "node-credentials"],
  ["crates/zae-tunnel-agent/src/unregister.rs", "node-credentials"],
  ["crates/zae-tunnel-agent/src/tunnels.rs", "node-credentials"],
  ["crates/zae-tunnel-agent/src/recording.rs", "node-credentials"],
  ["crates/zae-tunnel-agent/Cargo.toml", "node-credentials"],

  ["infra/github-actions.ts", "iam"],
  ["infra/account.ts", "iam"],
  ["infra/cdk.json", "iam"],
  ["infra/a-new-stack.ts", "iam"],
  [".github/workflows/deploy-test.yml", "iam"],
  [".github/workflows/checks.yml", "iam"],
  [".github/workflows/a-new-workflow.yml", "iam"],
];

test("the list names each control, in order, and the table above has a path of each", () => {
  const listed = run(["list"]);
  assert.equal(listed.status, 0, listed.stderr);
  assert.deepEqual(lines(listed.stdout), LIST);
  const covered = new Set(PATHS.flatMap(([, controls]) => controls.split(" ")));
  assert.deepEqual(
    LIST.filter((control) => !covered.has(control)),
    [],
  );
});

test("a path of a control prints its controls", () => {
  const wrong = [];
  for (const [path, controls] of PATHS) {
    const answer = run(["controls"], { paths: [path] });
    assert.equal(answer.status, 0, answer.stderr);
    const expected = controls.split(" ").join("\n");
    if (answer.stdout !== `${expected}\n`) {
      wrong.push(`${path}: ${lines(answer.stdout).join(" ") || "nothing"}`);
    }
  }
  assert.deepEqual(wrong, []);
});

test("a path of no control prints nothing, and so does a document or a test of one", () => {
  const answer = run(["controls"], {
    paths: [
      "README.md",
      "Cargo.lock",
      "crates/zae-tunnel-http/src/frame.rs",
      "crates/zae-tunnel-core/src/tunnel/given.rs",
      "scripts/upstream-drift/read.mjs",
      "crates/zae-tunnel-grant/tests/check.rs",
      "crates/zae-tunnel-client/src/sign_in/README.md",
      "packages/zae-tunnel-cdk/test/broker.test.mjs",
      "infra/test/github-actions.test.mjs",
      "crates/zae-tunnel-python/tests/test_client.py",
    ],
  });
  assert.equal(answer.status, 0, answer.stderr);
  assert.equal(answer.stdout, "");
});

test("several paths print each control once, in the list's order, and a last line with no newline counts", () => {
  const answer = run(["controls"], {
    input: [
      "infra/account.ts",
      "crates/zae-tunnel-grant/src/lib.rs",
      "infra/account.ts",
      "crates/zae-tunnel-client/src/sign_in/store.rs",
    ].join("\n"),
  });
  assert.equal(answer.stdout, "grants\nsign-in\niam\n");
});

test("a path with a carriage return after it still counts", () => {
  const answer = run(["controls"], {
    input: "crates/zae-tunnel-agent/src/key.rs\r\n",
  });
  assert.equal(answer.stdout, "node-credentials\n");
});

test("a path git quoted, or no path at all, fails, so that Security runs", () => {
  for (const input of ['"infra/a\\"b.ts"\n', "", "\n"]) {
    const answer = run(["controls"], { input });
    assert.equal(answer.status, 1, JSON.stringify(input));
    assert.equal(answer.stdout, "");
    assert.match(answer.stderr, /^security-paths\.sh: /);
  }
});

test("every line of the table still matches a tracked file that is a control's code", () => {
  const tracked = lines(
    execFileSync("git", ["-c", "core.quotePath=false", "ls-files"], {
      cwd: root,
      encoding: "utf8",
    }),
  );
  const dead = run(["dead"], { paths: tracked });
  assert.equal(dead.status, 0, dead.stderr);
  assert.equal(dead.stdout, "");

  const moved = run(["dead"], {
    paths: tracked.filter(
      (path) => path !== "crates/zae-tunnel-agent/src/plain.rs",
    ),
  });
  assert.equal(
    moved.stdout,
    "plain-access crates/zae-tunnel-agent/src/plain.rs\n",
  );
});

test("anything but one known command is a usage error", () => {
  for (const args of [[], ["control"], ["controls", "extra"]]) {
    const answer = run(args);
    assert.equal(answer.status, 2, args.join(" "));
    assert.match(answer.stderr, /^usage: /);
  }
});
