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
  assert.match(
    ran.stderr,
    /answer for replaces is not a replacement of the API: FAILED, Template error/,
  );
  assert.match(ran.stderr, /nothing was written/);
  assert.ok(deletesStack(ran));
});

// Each case is held to what its answer is to say, not to its status alone.
test("an answer with the expected status that says something else stops the recording too", (t) => {
  const keeps = structuredClone(RECORDED.answers.keeps);
  keeps.Changes[0].ResourceChange.Replacement = "True";
  for (const [name, answer, said] of [
    [
      "none",
      {
        ...RECORDED.answers.none,
        StatusReason: "Template format error: Unresolved resource dependencies",
      },
      /answer for none is not a failure for having no change: FAILED, Template format error/,
    ],
    [
      "keeps",
      keeps,
      /answer for keeps is not a change that keeps the API: CREATE_COMPLETE; nothing was written/,
    ],
    [
      "outputs",
      RECORDED.answers.keeps,
      /answer for outputs is not a change set with no change of a resource/,
    ],
  ]) {
    const ran = record(t, {
      answers: { ...RECORDED.answers, [name]: answer },
    });

    assert.equal(ran.status, 1, ran.stderr);
    assert.equal(existsSync(ran.out), false);
    assert.match(ran.stderr, said);
  }
});

test("a stack that could not be deleted stops the recording, and hides no failure before it", (t) => {
  const deleted = record(t, { deleteFails: true });
  assert.equal(deleted.status, 1, deleted.stderr);
  assert.equal(existsSync(deleted.out), false);
  assert.match(
    deleted.stderr,
    /may still stand .*aws cloudformation delete-stack --stack-name zae-tunnel-record-change-sets/,
  );
  assert.match(deleted.stderr, /was not deleted; nothing was written/);

  const both = record(t, {
    deleteFails: true,
    answers: {
      ...RECORDED.answers,
      none: { ...RECORDED.answers.none, Status: "CREATE_COMPLETE" },
    },
  });
  assert.equal(both.status, 1, both.stderr);
  assert.equal(existsSync(both.out), false);
  assert.match(both.stderr, /may still stand/);
  assert.match(
    both.stderr,
    /answer for none is not a failure for having no change: CREATE_COMPLETE, The submitted/,
  );
});
