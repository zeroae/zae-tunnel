// The recorder of the change sets of a stack that nests others,
// test/recorded/record-nested.mjs, with a stand-in for AWS's command line that answers with
// the recording itself: it writes a recording only when each change set came back as its
// case expects, and deletes its stack and its bucket either way (#403).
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

const RECORD = join(import.meta.dirname, "recorded", "record-nested.mjs");
const RECORDED = JSON.parse(
  readFileSync(
    join(import.meta.dirname, "recorded", "nested-change-sets.json"),
    "utf8",
  ),
);
const BUCKET = "zae-tunnel-record-nested-111122223333-us-east-1";
// The id CloudFormation gives a wait condition's handle: a URL it signed, with a token.
const SIGNED =
  "https://cloudformation-waitcondition-us-east-1.s3.amazonaws.com/nothing?X-Amz-Security-Token=of-aws";

// AWS's command line: it logs how it was called, keeps the templates put in the bucket, and
// answers for the change set `record-<case>`, and for the nested ones it names, with the
// answers given for the case.
const STAND_IN = `#!/usr/bin/env node
const { appendFileSync, existsSync, readFileSync, writeFileSync } = require("node:fs");
const state = JSON.parse(readFileSync(process.env.STAND_IN, "utf8"));
const kept = existsSync(state.kept)
  ? JSON.parse(readFileSync(state.kept, "utf8"))
  : { objects: {}, templates: {} };
const keep = () => writeFileSync(state.kept, JSON.stringify(kept));
const args = process.argv.slice(2);
appendFileSync(state.log, JSON.stringify(args) + "\\n");
const option = (name) => args[args.indexOf(name) + 1];
const answer = (given) => process.stdout.write(JSON.stringify(given));
const [service, call, waited] = args;
if (state.fails.includes(call) || state.fails.includes(waited)) process.exit(254);
if (service === "--version") console.log("aws-cli/0.0.0 Python/3 Linux/6");
if (service === "sts") answer({ Account: "111122223333" });
if (call === "put-object") {
  kept.objects[option("--key")] = JSON.parse(readFileSync(option("--body"), "utf8"));
  keep();
}
if (call === "list-stack-resources") {
  const name = option("--stack-name");
  const [at] = Object.keys(state.resources).filter((id) =>
    id === "root"
      ? name === "zae-tunnel-record-nested"
      : Object.values(state.resources).some(({ StackResourceSummaries: all }) =>
          all.some(
            (one) =>
              one.PhysicalResourceId === name && one.LogicalResourceId === id,
          ),
        ),
  );
  const { StackResourceSummaries: all } = state.resources[at];
  const handle = {
    LogicalResourceId: "nothing",
    PhysicalResourceId: state.signed,
    ResourceType: "AWS::CloudFormation::WaitConditionHandle",
  };
  answer({ StackResourceSummaries: at === "root" ? [handle, ...all] : all });
}
if (call === "create-change-set") {
  // The template of each stack the case's answers are of, as its URL names it.
  const at = { root: JSON.parse(option("--template-body")) };
  const follow = ({ Resources }) => {
    for (const [id, { Type, Properties }] of Object.entries(Resources)) {
      if (Type !== "AWS::CloudFormation::Stack") continue;
      at[id] = kept.objects[Properties.TemplateURL.split("/").at(-1)];
      follow(at[id]);
    }
  };
  follow(at.root);
  const answers = state.answers[option("--change-set-name").slice("record-".length)];
  for (const [id, { ChangeSetId }] of Object.entries(answers)) {
    kept.templates[ChangeSetId] = at[id];
  }
  keep();
}
if (call === "describe-change-set") {
  const name = option("--change-set-name");
  const all = Object.values(state.answers);
  answer(
    name.startsWith("arn:")
      ? all
          .flatMap((answers) => Object.values(answers))
          .find(({ ChangeSetId }) => ChangeSetId === name)
      : state.answers[name.slice("record-".length)].root,
  );
}
if (call === "get-template") {
  answer({ TemplateBody: kept.templates[option("--change-set-name")] });
}
if (call === "list-buckets") answer({ Buckets: state.buckets });
if (call === "list-change-sets") answer({ Summaries: [] });
if (call === "list-stacks") answer({ StackSummaries: [] });
`;

/** Runs the recorder with the stand-in; what it said, did and wrote. */
function record(
  t,
  { answers = RECORDED.answers, fails = [], buckets = [] } = {},
) {
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-record-"));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  writeFileSync(join(folder, "aws"), STAND_IN, { mode: 0o755 });
  const log = join(folder, "calls.jsonl");
  const state = join(folder, "state.json");
  writeFileSync(
    state,
    JSON.stringify({
      log,
      kept: join(folder, "kept.json"),
      answers,
      resources: RECORDED.resources,
      signed: SIGNED,
      fails,
      buckets,
    }),
  );
  const out = join(folder, "nested-change-sets.json");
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
  const calls = readFileSync(log, "utf8")
    .trim()
    .split("\n")
    .map((line) => JSON.parse(line));
  return { ...ran, calls, out };
}

const called = ({ calls }, name) => calls.filter(([, call]) => call === name);

/** Asserts that the stack, the bucket and each object put in it were deleted. */
function assertDeleted(ran) {
  const key = (call) => call[call.indexOf("--key") + 1];
  assert.equal(called(ran, "delete-stack").length, 1);
  assert.equal(called(ran, "delete-bucket").length, 1);
  assert.deepEqual(
    called(ran, "delete-object").map(key).sort(),
    called(ran, "put-object").map(key).sort(),
  );
}

test("each nested change set answered as its case expects is written, and the stack and its bucket are deleted", (t) => {
  const ran = record(t);

  assert.equal(ran.status, 0, ran.stderr);
  const written = JSON.parse(readFileSync(ran.out, "utf8"));
  for (const part of ["ids", "resources", "answers"]) {
    assert.deepEqual(written[part], RECORDED[part]);
  }
  assertDeleted(ran);
  assert.deepEqual(called(ran, "execute-change-set"), []);
});

test("neither recording of change sets holds a URL that AWS signed", (t) => {
  const ran = record(t);
  assert.equal(ran.status, 0, ran.stderr);
  for (const file of [
    ran.out,
    join(import.meta.dirname, "recorded", "nested-change-sets.json"),
    join(import.meta.dirname, "recorded", "change-sets.json"),
  ]) {
    assert.doesNotMatch(readFileSync(file, "utf8"), /X-Amz-/);
  }
});

test("a nested change set that is not as its case expects stops the recording, it is shown, nothing is written, and the stack and its bucket are deleted", (t) => {
  const { tunnel, issuer } = RECORDED.ids;
  for (const [name, id, spoil] of [
    ["broker", tunnel, (change) => ({ ...change, Replacement: "False" })],
    ["issuer", issuer, (change) => ({ ...change, Replacement: "False" })],
    ["keeps", issuer, (change) => ({ ...change, Replacement: "True" })],
    ["moves", "root", (change) => ({ ...change, Action: "Modify" })],
    ["excluded", "root", (change) => ({ ...change, Replacement: "True" })],
  ]) {
    const answers = structuredClone(RECORDED.answers);
    const [change] = answers[name][id].Changes;
    change.ResourceChange = spoil(change.ResourceChange);

    const ran = record(t, { answers });

    assert.equal(ran.status, 1, ran.stderr);
    assert.equal(existsSync(ran.out), false);
    assert.ok(
      ran.stderr.includes(
        `CloudFormation's answer is not what the case is for: ${name}; nothing was written`,
      ),
      ran.stderr,
    );
    assertDeleted(ran);
  }

  // One with no change, made all the same.
  const answers = structuredClone(RECORDED.answers);
  answers.none.root.Status = "CREATE_COMPLETE";
  const ran = record(t, { answers });
  assert.equal(ran.status, 1, ran.stderr);
  assert.match(ran.stderr, /is not what the case is for: none; nothing/);
});

// The recording says that the nested change sets went, so a look that failed stops it.
test("a nested change set that could not be looked for once deleted stops the recording", (t) => {
  const ran = record(t, { fails: ["list-change-sets"] });

  assert.equal(ran.status, 1, ran.stderr);
  assert.equal(existsSync(ran.out), false);
  assert.match(ran.stderr, /list-change-sets failed; nothing was written/);
  assertDeleted(ran);
});

test("a stack or a bucket that could not be deleted stops the recording, keeps neither from being deleted, and says how to delete it", (t) => {
  const stack = record(t, { fails: ["stack-delete-complete"] });
  assert.equal(stack.status, 1, stack.stderr);
  assert.equal(existsSync(stack.out), false);
  assert.match(
    stack.stderr,
    /may still stand .*`aws cloudformation delete-stack --stack-name zae-tunnel-record-nested --region us-east-1 --profile recorder`/,
  );
  assertDeleted(stack);

  const bucket = record(t, { fails: ["delete-bucket"] });
  assert.equal(bucket.status, 1, bucket.stderr);
  assert.equal(existsSync(bucket.out), false);
  assert.ok(
    bucket.stderr.includes(
      `\`aws s3 rb s3://${BUCKET} --force --region us-east-1 --profile recorder\``,
    ),
    bucket.stderr,
  );
  assertDeleted(bucket);
});

// What an earlier run left is not this run's to delete: it says how. S3 makes a bucket again
// with no error for whoever has it in us-east-1, so it is looked for first.
test("a bucket left by an earlier run stops the recording before it makes or deletes anything", (t) => {
  const ran = record(t, { buckets: [{ Name: BUCKET }] });

  assert.equal(ran.status, 1, ran.stderr);
  assert.equal(existsSync(ran.out), false);
  assert.match(ran.stderr, /stands from an earlier run, delete it with/);
  for (const call of ["create-bucket", "create-stack", "delete-bucket"]) {
    assert.deepEqual(called(ran, call), []);
  }
});

test("a stack or a bucket that could not be made stops the recording, and only what was made is deleted", (t) => {
  const bucket = record(t, { fails: ["create-bucket"] });
  assert.equal(bucket.status, 1, bucket.stderr);
  assert.equal(existsSync(bucket.out), false);
  assert.match(bucket.stderr, /stands from an earlier run, delete it with/);
  assert.deepEqual(called(bucket, "delete-stack"), []);
  assert.deepEqual(called(bucket, "delete-bucket"), []);

  const stack = record(t, { fails: ["create-stack"] });
  assert.equal(stack.status, 1, stack.stderr);
  assert.equal(existsSync(stack.out), false);
  assert.match(stack.stderr, /stands from an earlier run, delete it with/);
  assert.deepEqual(called(stack, "delete-stack"), []);
  assert.equal(called(stack, "delete-bucket").length, 1);
});
