// scripts/ci/security-paths.sh: changed paths in, the security controls they touch
// out, which is how foresight:review decides whether its Security reviewer runs.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { join } from "node:path";
import { test } from "node:test";

const root = join(import.meta.dirname, "..");
const script = join(root, "scripts/ci/security-paths.sh");
const run = (command, paths = []) =>
  spawnSync("bash", [script, ...(command ? [command] : [])], {
    cwd: root,
    encoding: "utf8",
    input: paths.map((path) => `${path}\n`).join(""),
  });
const lines = (text) => text.split("\n").filter(Boolean);

// A path of each control, in the list's order, each in that control alone.
const CONTROLS = {
  "access-decisions": "crates/zae-tunnel-broker/src/tunnels.rs",
  grants: "crates/zae-tunnel-grant/src/lib.rs",
  "sign-in": "crates/zae-tunnel-client/src/sign_in/store.rs",
  "plain-access": "crates/zae-tunnel-agent/src/plain.rs",
  "node-credentials": "crates/zae-tunnel-agent/src/key.rs",
  iam: "infra/github-actions.ts",
};

test("the list names each control, in order, and the test has a path of each", () => {
  const listed = run("list");
  assert.equal(listed.status, 0, listed.stderr);
  assert.deepEqual(lines(listed.stdout), Object.keys(CONTROLS));
});

test("a path of a control prints that control", () => {
  for (const [control, path] of Object.entries(CONTROLS)) {
    const answer = run("controls", [path]);
    assert.equal(answer.status, 0, answer.stderr);
    assert.equal(answer.stdout, `${control}\n`, path);
  }
});

test("the broker's access decisions, its grants and its sign-in all count, where they meet too", () => {
  const answer = run("controls", [
    "crates/zae-tunnel-broker/src/lib.rs",
    "crates/zae-tunnel-broker/src/sessions.rs",
  ]);
  assert.equal(answer.stdout, "access-decisions\ngrants\nsign-in\n");
});

test("the agent's core counts where it checks a grant and where it lets a plain session in", () => {
  for (const [path, control] of [
    ["crates/zae-tunnel-core/src/tunnel/agent.rs", "grants\n"],
    ["crates/zae-tunnel-core/src/tunnel/streams.rs", "grants\n"],
    ["crates/zae-tunnel-core/src/arrival.rs", "plain-access\n"],
  ]) {
    assert.equal(run("controls", [path]).stdout, control, path);
  }
});

test("the construct is its IAM and its sign-in, and everything under infra/ is IAM, but its tests", () => {
  assert.equal(
    run("controls", ["packages/zae-tunnel-cdk/src/broker.ts"]).stdout,
    "sign-in\niam\n",
  );
  for (const path of [
    "infra/github-actions.ts",
    "infra/account.ts",
    "infra/cdk.json",
    "infra/a-new-stack.ts",
  ]) {
    assert.equal(run("controls", [path]).stdout, "iam\n", path);
  }
  assert.equal(
    run("controls", ["infra/test/github-actions.test.mjs"]).stdout,
    "",
  );
});

test("a path of no control prints nothing, and so does a document or a test of one", () => {
  const answer = run("controls", [
    "README.md",
    "crates/zae-tunnel-http/src/frame.rs",
    "scripts/upstream-drift/read.mjs",
    "crates/zae-tunnel-grant/tests/check.rs",
    "crates/zae-tunnel-client/src/sign_in/README.md",
    "packages/zae-tunnel-cdk/test/broker.test.mjs",
    "crates/zae-tunnel-python/tests/test_client.py",
  ]);
  assert.equal(answer.status, 0, answer.stderr);
  assert.equal(answer.stdout, "");
});

test("several paths print each control once, in the list's order, and a last line with no newline counts", () => {
  const answer = spawnSync("bash", [script, "controls"], {
    cwd: root,
    encoding: "utf8",
    input: [
      CONTROLS.iam,
      CONTROLS.grants,
      CONTROLS.iam,
      CONTROLS["sign-in"],
    ].join("\n"),
  });
  assert.equal(answer.stdout, "grants\nsign-in\niam\n");
});

test("every line of the table still matches a tracked file that is a control's code", () => {
  const tracked = execFileSync(
    "git",
    ["-c", "core.quotePath=false", "ls-files"],
    {
      cwd: root,
      encoding: "utf8",
    },
  );
  const dead = run("dead", lines(tracked));
  assert.equal(dead.status, 0, dead.stderr);
  assert.equal(dead.stdout, "");

  const moved = run(
    "dead",
    lines(tracked).filter((path) => path !== CONTROLS["plain-access"]),
  );
  assert.equal(
    moved.stdout,
    "plain-access crates/zae-tunnel-agent/src/plain.rs\n",
  );
});

test("anything but one known command is a usage error", () => {
  for (const args of [[], ["control"], ["controls", "extra"]]) {
    const answer = spawnSync("bash", [script, ...args], {
      cwd: root,
      encoding: "utf8",
    });
    assert.equal(answer.status, 2, args.join(" "));
    assert.match(answer.stderr, /^usage: /);
  }
});
