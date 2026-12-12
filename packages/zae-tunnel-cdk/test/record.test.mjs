// The recorder of CloudFormation's change sets, test/recorded/record.mjs, with a stand-in for
// AWS's command line that answers with the recording itself: it writes a recording only when
// each change set came back as its case expects, and deletes its stack either way (#397).
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const RECORD = join(import.meta.dirname, "recorded", "record.mjs");
const RECORDED = JSON.parse(
  readFileSync(
    join(import.meta.dirname, "recorded", "change-sets.json"),
    "utf8",
  ),
);

// AWS's command line: it logs how it was called, and answers DescribeChangeSet for the
// change set `record-<case>` with the answer given for the case.
const STAND_IN = `#!/usr/bin/env node
const { appendFileSync, readFileSync } = require("node:fs");
const state = JSON.parse(readFileSync(process.env.STAND_IN, "utf8"));
const args = process.argv.slice(2);
appendFileSync(state.log, JSON.stringify(args) + "\\n");
if (args[0] === "--version") {
  console.log("aws-cli/0.0.0 Python/3 Linux/6 source/aarch64");
  process.exit(0);
}
const call = args.slice(0, 3).join(" ");
if (call === "cloudformation wait stack-delete-complete" && state.deleteFails) {
  process.exit(255);
}
if (args[1] === "describe-change-set") {
  const name = args[args.indexOf("--change-set-name") + 1].replace(/^record-/, "");
  process.stdout.write(JSON.stringify(state.answers[name]));
}
`;

/** Runs the recorder with the stand-in giving these answers; what it said, did and wrote. */
function record(t, { answers = RECORDED.answers, deleteFails = false } = {}) {
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-record-"));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  writeFileSync(join(folder, "aws"), STAND_IN, { mode: 0o755 });
  const log = join(folder, "calls.jsonl");
  const state = join(folder, "state.json");
  writeFileSync(state, JSON.stringify({ log, answers, deleteFails }));
  const out = join(folder, "change-sets.json");
  const ran = spawnSync(
    process.execPath,
    [RECORD, "--profile", "recorder", "--out", out],
    {
      env: {
        ...process.env,
        PATH: `${folder}:${process.env.PATH}`,
        STAND_IN: state,
      },
      encoding: "utf8",
    },
  );
  const calls = existsSync(log)
    ? readFileSync(log, "utf8")
        .trim()
        .split("\n")
        .map((line) => JSON.parse(line))
    : [];
  return { ...ran, calls, out };
}

const deletesStack = ({ calls }) =>
  calls.some(([, call]) => call === "delete-stack");
const executes = ({ calls }) =>
  calls.some(([, call]) => call === "execute-change-set");

test("each change set answered as its case expects is written, and the stack is deleted", (t) => {
  const ran = record(t);

  assert.equal(ran.status, 0, ran.stderr);
  const written = JSON.parse(readFileSync(ran.out, "utf8"));
  assert.deepEqual(written.answers, RECORDED.answers);
  assert.equal(written.api, RECORDED.api);
  assert.ok(deletesStack(ran));
  assert.ok(!executes(ran));
});

test("a change set that is not as its case expects stops the recording, nothing is written, and the stack is deleted", (t) => {
  // A replacement CloudFormation refused, as it would a template it took no longer.
  const ran = record(t, {
    answers: {
      ...RECORDED.answers,
      replaces: {
        ...RECORDED.answers.replaces,
        Changes: [],
        Status: "FAILED",
        StatusReason: "Template error",
      },
    },
  });

  assert.equal(ran.status, 1, ran.stderr);
  assert.equal(existsSync(ran.out), false);
  assert.match(ran.stderr, /replaces FAILED, not CREATE_COMPLETE/);
  assert.match(ran.stderr, /nothing was written/);
  assert.ok(deletesStack(ran));
});

test("a stack that could not be deleted hides no failure before it", (t) => {
  const ran = record(t, {
    deleteFails: true,
    answers: {
      ...RECORDED.answers,
      none: { ...RECORDED.answers.none, Status: "CREATE_COMPLETE" },
    },
  });

  assert.equal(ran.status, 1, ran.stderr);
  assert.equal(existsSync(ran.out), false);
  assert.match(ran.stderr, /none CREATE_COMPLETE, not FAILED/);
  assert.match(ran.stderr, /may still stand/);
});
