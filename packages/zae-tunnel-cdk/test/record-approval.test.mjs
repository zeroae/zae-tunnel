// The recorder of CDK's approvals, test/recorded/record-approval.mjs, and the update command
// it runs, with stand-ins for CDK's command line and AWS's: it writes a recording only when
// each case went as it expects, and deletes its stack either way (#406). CDK's stand-in
// says what CDK said on the live run, recorded in test/recorded/approval.json. The
// recorder's terminal is util-linux's `script`, so this runs on Linux.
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

const RECORD = join(import.meta.dirname, "recorded", "record-approval.mjs");
const RECORDED = JSON.parse(
  readFileSync(join(import.meta.dirname, "recorded", "approval.json"), "utf8"),
);
// CDK's words where it asks, and where it has no terminal to ask on.
const QUESTION = RECORDED.cases.flatMap(({ asked }) => asked)[0];
const REFUSAL = RECORDED.cases.find(({ refused }) => refused).refused;

// CDK's command line and AWS's, on one stack kept in a file. `cdk` asks for approval of a
// change set at each of the two steps, unless the policy is `never`, and refuses where it
// would ask with no terminal; `state.asks` says at which steps it asks at all.
const STAND_IN = `#!/usr/bin/env node
const { mkdirSync, readFileSync, writeFileSync, readSync } = require("node:fs");
const { basename, join } = require("node:path");
const file = process.env.STAND_IN;
const state = JSON.parse(readFileSync(file, "utf8"));
const command = basename(process.argv[1]);
const args = process.argv.slice(2);
const save = () => writeFileSync(file, JSON.stringify(state));
state.calls.push([command, ...args]);
save();
const option = (name) => {
  const joined = args.find((arg) => arg.startsWith(name + "="));
  if (joined) return joined.slice(name.length + 1);
  const at = args.indexOf(name);
  return at < 0 ? undefined : args[at + 1];
};
if (args[0] === "--version") {
  console.log("0.0.0 (build 0000000)");
  process.exit(0);
}
if (command === "cdk") {
  const step = option("--method");
  if (step === "prepare-change-set") {
    const roles = args.find((arg) => arg.startsWith("roles="));
    state.changeSet = Number(roles.slice("roles=".length));
    mkdirSync(option("--output"), { recursive: true });
    writeFileSync(join(option("--output"), "manifest.json"), JSON.stringify({
      artifacts: { [args[1]]: { type: "aws:cloudformation:stack", properties: {} } },
    }));
  }
  if (state.asks.includes(step) && option("--require-approval") !== "never") {
    if (!process.stdout.isTTY) {
      console.error(state.refusal);
      if (step === "prepare-change-set") state.changeSet = null;
      save();
      process.exit(1);
    }
    process.stdout.write(state.question + " ");
    const answer = Buffer.alloc(16);
    readSync(0, answer);
    if (!answer.toString().startsWith("y")) process.exit(1);
  }
  if (step === "execute-change-set") {
    state.roles = state.changeSet;
    state.changeSet = null;
  }
  save();
  process.exit(0);
}
const call = args[1] === "wait" ? args[2] : args[1];
if (state.fails === call) process.exit(254);
const answer = {
  "describe-change-set": { Status: "CREATE_COMPLETE", Changes: [] },
  "list-stack-resources": {
    StackResourceSummaries: Array.from({ length: state.roles }, (_, at) => ({
      ResourceType: "AWS::IAM::Role",
      LogicalResourceId: "role" + (at + 1),
    })),
  },
  "list-change-sets": {
    Summaries: state.changeSet === null ? [] : [{ ChangeSetName: "zae-tunnel-update" }],
  },
}[call];
if (answer) process.stdout.write(JSON.stringify(answer));
`;

/** Runs the recorder; what it said and wrote, and each call it and the update command made. */
function record(
  t,
  { asks = ["prepare-change-set", "execute-change-set"], fails } = {},
) {
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-record-approval-"));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  for (const command of ["cdk", "aws"]) {
    writeFileSync(join(folder, command), STAND_IN, { mode: 0o755 });
  }
  const state = join(folder, "state.json");
  writeFileSync(
    state,
    JSON.stringify({
      asks,
      fails,
      question: QUESTION,
      refusal: REFUSAL,
      roles: 0,
      changeSet: null,
      calls: [],
    }),
  );
  const out = join(folder, "approval.json");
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
      timeout: 60_000,
    },
  );
  const { calls } = JSON.parse(readFileSync(state, "utf8"));
  return { ...ran, calls, out };
}

/** Whether the recorder deleted its stack. */
const deleted = ({ calls }) =>
  calls.some(
    ([command, , call]) => command === "aws" && call === "delete-stack",
  );

const linux = {
  skip: process.platform !== "linux" && "the terminal is util-linux's `script`",
};

test(
  "cases that went as they expect are written, and the stack is deleted",
  linux,
  (t) => {
    const ran = record(t);

    assert.equal(ran.status, 0, ran.stderr);
    assert.ok(deleted(ran));
    const { cdk, cases } = JSON.parse(readFileSync(ran.out, "utf8"));
    assert.equal(cdk, "0.0.0");
    // Given CDK's answers of the live run, the update command goes as it went there.
    assert.deepEqual(cases, RECORDED.cases);
    // The profile names an account, so the recording does not hold it.
    assert.doesNotMatch(readFileSync(ran.out, "utf8"), /recorder/);
  },
);

test(
  "a case that went another way stops the recording, nothing is written, and the stack is deleted",
  linux,
  (t) => {
    const ran = record(t, { asks: ["prepare-change-set"] });

    assert.equal(ran.status, 1, ran.stdout);
    assert.match(ran.stderr, /did not go as expected/);
    assert.ok(!existsSync(ran.out));
    assert.ok(deleted(ran));
  },
);

test(
  "a stack that could not be made is not deleted, since it may be another's",
  linux,
  (t) => {
    const ran = record(t, { fails: "create-stack" });

    assert.equal(ran.status, 1, ran.stdout);
    assert.match(
      ran.stderr,
      /delete-stack --stack-name zae-tunnel-record-approval --region us-east-1 --profile recorder/,
    );
    assert.ok(!existsSync(ran.out));
    assert.ok(!deleted(ran));
  },
);

test(
  "a stack that could not be deleted stops the recording, and says how to delete it",
  linux,
  (t) => {
    const ran = record(t, { fails: "stack-delete-complete" });

    assert.equal(ran.status, 1, ran.stdout);
    assert.match(ran.stderr, /may still stand/);
    assert.match(ran.stderr, /was not deleted; nothing was written/);
    assert.ok(!existsSync(ran.out));
  },
);
