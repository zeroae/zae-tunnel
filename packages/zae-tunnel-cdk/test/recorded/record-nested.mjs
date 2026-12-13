#!/usr/bin/env node
// Records what CloudFormation answers for the change set of a stack that nests others, made
// with nested stacks included as CDK's command line makes it for `zae-tunnel-cdk-update`
// (bin/update.mjs), and writes it, sanitised, to nested-change-sets.json beside this file,
// or to the file `--out` names. README.md beside it says what ran and when. It writes to
// AWS: a bucket for the nested stacks' templates, which CloudFormation reads from S3 alone,
// and a stack with two nested in it. It makes a change set of each case, never executes
// one, and deletes the stack and the bucket again. Run it from the package's folder, built:
//
//   node test/recorded/record-nested.mjs --profile <profile> [--out <file>]
//
// The stacks hold a broker's API and an issuer's as the constructs make them, under their
// logical ids and with their marks (nested-app.mjs), and a handle that does nothing: no
// role, no key, nothing billed while they stand. A case that CloudFormation did not answer
// as it expects stops it, with nothing written and each such answer shown.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { isDeepStrictEqual, parseArgs } from "node:util";
import { API, NESTED, nestedDeployment } from "./nested-app.mjs";

const { values } = parseArgs({
  options: {
    profile: { type: "string" },
    out: {
      type: "string",
      default: join(import.meta.dirname, "nested-change-sets.json"),
    },
  },
});
if (!values.profile) {
  console.error("usage: record-nested.mjs --profile <profile> [--out <file>]");
  process.exit(2);
}
const { profile, out } = values;
const region = "us-east-1";
const stack = "zae-tunnel-record-nested";

/** What AWS's command line answers, parsed, or nothing where it answers nothing. */
function aws(args, { allowFailure = false } = {}) {
  const ran = spawnSync(
    "aws",
    [...args, "--region", region, "--profile", profile, "--output", "json"],
    { encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] },
  );
  if (ran.status !== 0) {
    if (allowFailure) return undefined;
    throw new Error(`aws ${args.slice(0, 2).join(" ")} failed`);
  }
  return ran.stdout.trim() === "" ? undefined : JSON.parse(ran.stdout);
}
const cloudformation = (call, ...args) =>
  aws(["cloudformation", call, ...args]);

const { templates, ids } = nestedDeployment();
const { Account: account } = aws(["sts", "get-caller-identity"]);
const bucket = `${stack}-${account}-${region}`;

// The two APIs alone, with names of the recording's own.
const api = ({ Resources }, id, properties) => ({
  ...Resources[id],
  Properties: {
    Name: `${stack}-${id}`,
    ProtocolType: "HTTP",
    ...properties,
  },
});
const handle = { Type: "AWS::CloudFormation::WaitConditionHandle" };
const nested = (TemplateURL) => ({ Type: NESTED, Properties: { TemplateURL } });

const folder = mkdtempSync(join(tmpdir(), `${stack}-`));
process.on("exit", () => rmSync(folder, { recursive: true, force: true }));
/** Each template in the bucket, by its key, which is of its content, as CDK's are. */
const uploaded = new Map();
function upload(template) {
  const text = JSON.stringify(template);
  const key = `${createHash("sha256").update(text).digest("hex")}.json`;
  if (!uploaded.has(key)) {
    const file = join(folder, key);
    writeFileSync(file, text);
    uploaded.set(key, template);
    aws([
      "s3api",
      "put-object",
      "--bucket",
      bucket,
      "--key",
      key,
      "--body",
      file,
    ]);
  }
  return `https://${bucket}.s3.${region}.amazonaws.com/${key}`;
}

/** The template of the stack, with the properties each API is given beside its own. */
function root({ broker = {}, issuer = {}, as = ids.tunnel, more = {} } = {}) {
  const inner = upload({
    Resources: {
      [ids.issuerApi]: api(templates.issuer, ids.issuerApi, issuer),
    },
  });
  const tunnel = upload({
    Resources: {
      [ids.brokerApi]: api(templates.tunnel, ids.brokerApi, broker),
      [ids.issuer]: nested(inner),
    },
  });
  return { Resources: { nothing: handle, [as]: nested(tunnel), ...more } };
}

// ProtocolType is the API's one property whose change replaces it (AWS's reference for
// AWS::ApiGatewayV2::Api); a WebSocket API needs a route selection expression too.
const replaced = {
  ProtocolType: "WEBSOCKET",
  RouteSelectionExpression: "$request.body.action",
};

/** A change set's changes, each as its logical id, its action and its replacement. */
const changesOf = ({ Changes }) =>
  (Changes ?? []).map(({ ResourceChange: change }) => [
    change.LogicalResourceId,
    change.Action,
    change.Replacement,
  ]);
const says = (answer, ...expected) =>
  answer !== undefined &&
  isDeepStrictEqual(
    changesOf(answer).sort(),
    expected.map((change) => [...change]).sort(),
  );
const { tunnel, issuer, brokerApi, issuerApi } = ids;
const kept = (id) => [id, "Modify", "False"];

// Each case: the template its change set is made from, against the stack as `root()` made
// it, and whether the answers, each stack's by its logical id and the stack's own as
// `root`, are what the case is for.
const cases = {
  broker: {
    template: () => root({ broker: replaced }),
    answered: (at) =>
      says(at.root, kept(tunnel)) &&
      changesOf(at[tunnel] ?? {}).some((change) =>
        isDeepStrictEqual(change, [brokerApi, "Modify", "True"]),
      ),
  },
  issuer: {
    template: () => root({ issuer: replaced }),
    answered: (at) =>
      says(at.root, kept(tunnel)) &&
      says(at[tunnel], kept(issuer)) &&
      says(at[issuer], [issuerApi, "Modify", "True"]),
  },
  keeps: {
    template: () => {
      const Description = "A change that keeps the API.";
      return root({ broker: { Description }, issuer: { Description } });
    },
    answered: (at) =>
      says(at.root, kept(tunnel)) &&
      says(at[tunnel], kept(brokerApi), kept(issuer)) &&
      says(at[issuer], kept(issuerApi)),
  },
  // The containing stack under another logical id, as one given another place in the app.
  moves: {
    template: () => root({ as: "movedTunnel" }),
    answered: (at) =>
      says(
        at.root,
        [tunnel, "Remove", undefined],
        ["movedTunnel", "Add", undefined],
      ),
  },
  // A change beside the nested stacks, which keep their templates.
  beside: {
    template: () => root({ more: { another: handle } }),
    answered: (at) =>
      changesOf(at.root).some((change) =>
        isDeepStrictEqual(change, ["another", "Add", undefined]),
      ),
  },
  none: {
    template: () => root(),
    // The words update.mjs reads as no change, as for a stack that nests none.
    answered: ({ root: { Status, StatusReason } }) =>
      Status === "FAILED" &&
      (StatusReason ?? "").startsWith(
        "The submitted information didn't contain changes.",
      ),
  },
  // As CDK's command line made it before 2.1124.0, with nested stacks not included.
  excluded: {
    template: () => root({ broker: replaced }),
    included: false,
    answered: (at) => says(at.root, kept(tunnel)) && at[tunnel] === undefined,
  },
};

/** The answer for a change set and for each nested one it names, by logical id. */
function describe(id, named, found = {}) {
  const answer = cloudformation("describe-change-set", ...named);
  found[id] = answer;
  for (const { ResourceChange: change } of answer.Changes ?? []) {
    if (change?.ResourceType !== NESTED || !change.ChangeSetId) continue;
    const at = change.LogicalResourceId;
    describe(at, ["--change-set-name", change.ChangeSetId], found);
    // What update.mjs reads a nested stack's new template by.
    const { TemplateBody } = cloudformation(
      "get-template",
      "--change-set-name",
      change.ChangeSetId,
    );
    const is = [...uploaded.values()].some((template) =>
      isDeepStrictEqual(template, TemplateBody),
    );
    if (change.Action !== "Remove" && !is) {
      throw new Error(`the change set of ${at} gave another template`);
    }
  }
  return found;
}

/** The stacks a change set made for a nested stack it would add, which hold nothing. */
const inReview = () =>
  aws([
    ...["cloudformation", "list-stacks"],
    ...["--stack-status-filter", "REVIEW_IN_PROGRESS"],
  ])
    .StackSummaries.filter(({ StackName }) => StackName.startsWith(`${stack}-`))
    .map(({ StackId }) => StackId);

const deleteStack = `aws cloudformation delete-stack --stack-name ${stack} --region ${region} --profile ${profile}`;
const deleteBucket = `aws s3 rb s3://${bucket} --force --region ${region} --profile ${profile}`;
const answers = {};
const resources = {};
const gone = {};
let left;
const made = { bucket: false, stack: false };
let failed;
try {
  // In us-east-1, S3 answers for a bucket that this account has as for one it made.
  const { Buckets } = aws(["s3api", "list-buckets", "--prefix", bucket]);
  if (Buckets?.some(({ Name }) => Name === bucket)) {
    throw new Error(`the bucket ${bucket} is there`);
  }
  aws(["s3api", "create-bucket", "--bucket", bucket]);
  made.bucket = true;
  const TemplateBody = JSON.stringify(root());
  cloudformation(
    "create-stack",
    "--stack-name",
    stack,
    "--template-body",
    TemplateBody,
  );
  made.stack = true;
  cloudformation("wait", "stack-create-complete", "--stack-name", stack);
  // What a nested stack nests, by which update.mjs finds what goes with a removed one.
  for (let name = stack, at = "root"; name; ) {
    // The nested stacks and the APIs alone: the handle's id is a URL that AWS signed, with
    // a token in it, which no file is to hold.
    const { StackResourceSummaries: listed } = cloudformation(
      "list-stack-resources",
      "--stack-name",
      name,
    );
    resources[at] = {
      StackResourceSummaries: listed.filter(
        ({ ResourceType }) => ResourceType === NESTED || ResourceType === API,
      ),
    };
    const inner = listed.find(({ ResourceType }) => ResourceType === NESTED);
    name = inner?.PhysicalResourceId;
    at = inner?.LogicalResourceId;
  }
  for (const [name, { template, included = true }] of Object.entries(cases)) {
    const named = [
      "--stack-name",
      stack,
      "--change-set-name",
      `record-${name}`,
    ];
    cloudformation(
      "create-change-set",
      ...named,
      ...["--change-set-type", "UPDATE"],
      ...(included ? ["--include-nested-stacks"] : []),
      ...["--template-body", JSON.stringify(template())],
    );
    // The waiter fails on a FAILED change set, as one with no change is.
    aws(["cloudformation", "wait", "change-set-create-complete", ...named], {
      allowFailure: true,
    });
    answers[name] = describe("root", named);
    cloudformation("delete-change-set", ...named);
    // Whether the nested change sets went with it. For a stack that went too, by its ARN,
    // CloudFormation lists none, and does not fail (2026-12-13, with aws-cli 2.41.0).
    const nestedSets = Object.entries(answers[name]).filter(
      ([id]) => id !== "root",
    );
    gone[name] = nestedSets.every(([, { StackId, ChangeSetId }]) => {
      const listed = cloudformation(
        "list-change-sets",
        "--stack-name",
        StackId,
      );
      return !listed.Summaries.some(
        (summary) =>
          summary.ChangeSetId === ChangeSetId &&
          summary.Status !== "DELETE_PENDING" &&
          summary.Status !== "DELETE_IN_PROGRESS",
      );
    });
  }
  // What the deleted change sets leave of the nested stacks they would have added.
  left = inReview();
  const other = Object.entries(cases)
    .filter(([name, { answered }]) => !answered(answers[name]))
    .map(([name]) => name);
  for (const name of other) {
    console.error(`${name}: ${JSON.stringify(answers[name], null, 2)}`);
  }
  if (other.length > 0) {
    throw new Error(
      `CloudFormation's answer is not what the case is for: ${other.join(", ")}`,
    );
  }
} catch (error) {
  failed = error;
}
// The stack and the bucket go whatever happened, and a failure to delete one hides no
// failure before it, nor keeps the other.
for (const [what, is, command, remove] of [
  [
    `the stack ${stack}`,
    made.stack,
    deleteStack,
    () => {
      cloudformation("delete-stack", "--stack-name", stack);
      cloudformation("wait", "stack-delete-complete", "--stack-name", stack);
      for (const id of inReview()) {
        cloudformation("delete-stack", "--stack-name", id);
        cloudformation("wait", "stack-delete-complete", "--stack-name", id);
      }
    },
  ],
  [
    `the bucket ${bucket}`,
    made.bucket,
    deleteBucket,
    () => {
      for (const key of uploaded.keys()) {
        aws(["s3api", "delete-object", "--bucket", bucket, "--key", key]);
      }
      aws(["s3api", "delete-bucket", "--bucket", bucket]);
    },
  ],
]) {
  if (!is) continue;
  try {
    remove();
  } catch (error) {
    console.error(
      `record-nested.mjs: ${what} may still stand (${error.message}): delete it with \`${command}\` before recording again`,
    );
    failed ??= new Error(`${what} was not deleted`);
  }
}
if (failed) {
  console.error(`record-nested.mjs: ${failed.message}; nothing was written`);
  if (!made.stack) {
    console.error(
      `record-nested.mjs: where a stack or a bucket stands from an earlier run, delete it with \`${deleteStack}\` and \`${deleteBucket}\`, and record again`,
    );
  }
  process.exit(1);
}

// Sanitised: the account, each API's id, and each id AWS made take a placeholder, the same
// one wherever the same id stands, since an answer names a nested stack and its change set
// by them.
let text = JSON.stringify(
  { resources, gone, left, answers },
  null,
  2,
).replaceAll(account, "111122223333");
/** Puts a placeholder, numbered from one, in place of each of these. */
function placeholders(found, made) {
  for (const [at, id] of [...new Set(found)].entries()) {
    text = text.replaceAll(id, made(at + 1));
  }
}
placeholders(
  text.match(/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g) ??
    [],
  (n) => `00000000-0000-0000-0000-${String(n).padStart(12, "0")}`,
);
// The end CloudFormation gives a nested stack's name, and its change set's, and what is left
// of it where the name is cut short to nest another.
placeholders(
  text.match(/(?<=-)(?=[0-9]*[A-Z])(?:[A-Z0-9]{8,13}\b|[A-Z0-9]{6}(?=-))/g) ??
    [],
  (n) => `NESTED${String(n).padStart(6, "0")}`,
);
placeholders(
  Object.values(resources)
    .flatMap(({ StackResourceSummaries }) => StackResourceSummaries)
    .filter(({ ResourceType }) => ResourceType === API)
    .map(({ PhysicalResourceId }) => PhysicalResourceId),
  (n) => `abcde${String(n).padStart(5, "0")}`,
);
const version = spawnSync("aws", ["--version"], { encoding: "utf8" })
  .stdout.trim()
  .split(" ")[0];
writeFileSync(
  out,
  `${JSON.stringify(
    {
      recorded: new Date().toISOString(),
      cli: version,
      ids,
      ...JSON.parse(text),
    },
    null,
    2,
  )}\n`,
);
console.log(`recorded ${Object.keys(answers).join(", ")}`);
