#!/usr/bin/env node
// Records what CloudFormation answers to DescribeChangeSet for the change sets that
// `zae-tunnel-cdk-update` reads (bin/update.mjs), on a stack of its own, and writes them,
// sanitised, to change-sets.json beside this file, or to the file `--out` names. README.md
// beside it says what ran and when. It writes to AWS: it creates the stack, makes a change
// set of each case and never executes one, and deletes the stack again. Run it from the
// package's folder, built:
//
//   node test/recorded/record.mjs --profile <profile> [--stack <name>] [--out <file>]
//
// A case whose change set CloudFormation did not answer as the case expects stops it, with
// nothing written, so a recording never holds an answer for the wrong case.
//
// The stack holds the issuer's API as the construct makes it, under its logical id and with
// its mark, and one output, so a recorded change names the resource the tests give it. It
// holds nothing else: no role, no key, nothing billed while it stands.
import { spawnSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { parseArgs } from "node:util";
import { App, Stack } from "aws-cdk-lib";
import { Template } from "aws-cdk-lib/assertions";
import { Issuer } from "../../dist/index.js";

const { values } = parseArgs({
  options: {
    profile: { type: "string" },
    stack: { type: "string", default: "zae-tunnel-record-change-sets" },
    out: {
      type: "string",
      default: join(import.meta.dirname, "change-sets.json"),
    },
  },
});
if (!values.profile) {
  console.error(
    "usage: record.mjs --profile <profile> [--stack <name>] [--out <file>]",
  );
  process.exit(2);
}
const { profile, stack, out } = values;
const region = "us-east-1";

/** What AWS's command line answers, parsed, or nothing where it answers nothing. */
function aws(args, { allowFailure = false } = {}) {
  const ran = spawnSync(
    "aws",
    [...args, "--region", region, "--profile", profile, "--output", "json"],
    { encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] },
  );
  if (ran.status !== 0 && !allowFailure) {
    throw new Error(`aws ${args.slice(0, 2).join(" ")} failed`);
  }
  return ran.stdout.trim() === "" ? undefined : JSON.parse(ran.stdout);
}

// The issuer's API, as the construct makes it.
const synthesized = Template.fromStack(
  (() => {
    const scope = new Stack(new App(), "zae-tunnel-home", {
      env: { account: "111122223333", region },
    });
    new Issuer(scope, "github");
    return scope;
  })(),
).toJSON();
const [[api, resource]] = Object.entries(synthesized.Resources).filter(
  ([, { Type, Properties }]) =>
    Type === "AWS::ApiGatewayV2::Api" && Properties.Name.endsWith("-issuer"),
);

const base = {
  Resources: {
    [api]: {
      ...resource,
      Properties: { ...resource.Properties, Name: `${stack}-issuer` },
    },
  },
  Outputs: { Url: { Value: { "Fn::GetAtt": [api, "ApiEndpoint"] } } },
};
const withApi = (properties) => ({
  ...base,
  Resources: {
    [api]: {
      ...base.Resources[api],
      Properties: { ...base.Resources[api].Properties, ...properties },
    },
  },
});

// Each case: the template a change set is made from, against the stack as `base` made it,
// what CloudFormation is to answer for it, and whether its answer is that.
const made = ({ Status }) => Status === "CREATE_COMPLETE";
/**
 * Whether the answer's changes are these and no others, in this order, each as its logical
 * id, its action and its replacement: test/update.test.mjs reads them so.
 */
const changesAre = ({ Changes }, ...expected) =>
  (Changes ?? []).length === expected.length &&
  expected.every(([id, Action, Replacement], at) => {
    const change = Changes[at].ResourceChange;
    return (
      change?.LogicalResourceId === id &&
      change.Action === Action &&
      change.Replacement === Replacement
    );
  });
const cases = {
  // ProtocolType is the API's one property whose change replaces it (AWS's reference for
  // AWS::ApiGatewayV2::Api); a WebSocket API needs a route selection expression too.
  replaces: {
    template: withApi({
      ProtocolType: "WEBSOCKET",
      RouteSelectionExpression: "$request.body.action",
    }),
    expected: "a replacement of the API",
    answered: (answer) =>
      made(answer) && changesAre(answer, [api, "Modify", "True"]),
  },
  keeps: {
    template: withApi({ Description: "A change that keeps the API." }),
    expected: "a change that keeps the API",
    answered: (answer) =>
      made(answer) && changesAre(answer, [api, "Modify", "False"]),
  },
  // The API under another logical id, as a construct given another place in the app.
  removes: {
    template: {
      ...base,
      Resources: { movedApi1234ABCD: base.Resources[api] },
      Outputs: {
        Url: { Value: { "Fn::GetAtt": ["movedApi1234ABCD", "ApiEndpoint"] } },
      },
    },
    expected: "a removal of the API",
    answered: (answer) =>
      made(answer) &&
      changesAre(
        answer,
        [api, "Remove", undefined],
        ["movedApi1234ABCD", "Add", undefined],
      ),
  },
  outputs: {
    template: {
      ...base,
      Outputs: { ...base.Outputs, Id: { Value: { Ref: api } } },
    },
    expected: "a change set with no change of a resource",
    answered: (answer) => made(answer) && changesAre(answer),
  },
  // The words CDK's command line, and update.mjs, read as no change.
  none: {
    template: base,
    expected: "a failure for having no change",
    answered: ({ Status, StatusReason }) =>
      Status === "FAILED" &&
      (StatusReason ?? "").startsWith(
        "The submitted information didn't contain changes.",
      ),
  },
};

const deleteStack = `aws cloudformation delete-stack --stack-name ${stack} --region ${region} --profile ${profile}`;
const answers = {};
let failed;
try {
  aws([
    "cloudformation",
    "create-stack",
    "--stack-name",
    stack,
    "--template-body",
    JSON.stringify(base),
  ]);
} catch (error) {
  console.error(
    `record.mjs: ${error.message}: where the stack ${stack} stands from an earlier run, delete it with \`${deleteStack}\` and record again; nothing was written`,
  );
  process.exit(1);
}
try {
  aws([
    "cloudformation",
    "wait",
    "stack-create-complete",
    "--stack-name",
    stack,
  ]);
  for (const [name, { template, expected, answered }] of Object.entries(
    cases,
  )) {
    const named = [
      "--stack-name",
      stack,
      "--change-set-name",
      `record-${name}`,
    ];
    aws([
      "cloudformation",
      "create-change-set",
      ...named,
      "--change-set-type",
      "UPDATE",
      "--template-body",
      JSON.stringify(template),
    ]);
    // The waiter fails on a FAILED change set, which `none` is to be.
    aws(["cloudformation", "wait", "change-set-create-complete", ...named], {
      allowFailure: true,
    });
    answers[name] = aws(["cloudformation", "describe-change-set", ...named]);
    aws(["cloudformation", "delete-change-set", ...named]);
    if (!answered(answers[name])) {
      const { Status, StatusReason } = answers[name];
      throw new Error(
        `CloudFormation's answer for ${name} is not ${expected}: ${Status}${StatusReason ? `, ${StatusReason}` : ""}`,
      );
    }
  }
} catch (error) {
  failed = error;
}
// The stack goes whatever happened, and a failure to delete it hides no failure before it.
try {
  aws(["cloudformation", "delete-stack", "--stack-name", stack]);
  aws([
    "cloudformation",
    "wait",
    "stack-delete-complete",
    "--stack-name",
    stack,
  ]);
} catch (error) {
  console.error(
    `record.mjs: the stack ${stack} may still stand (${error.message}): delete it with \`${deleteStack}\` before recording again`,
  );
  failed ??= new Error(`the stack ${stack} was not deleted`);
}
if (failed) {
  console.error(`record.mjs: ${failed.message}; nothing was written`);
  process.exit(1);
}

// Sanitised: the account, the API's id and each id AWS made take a placeholder.
const account = /arn:aws:cloudformation:[^:]+:(\d{12}):/.exec(
  answers.none.StackId,
)[1];
const apiIds = new Set(
  Object.values(answers)
    .flatMap(({ Changes }) => Changes ?? [])
    .map(({ ResourceChange }) => ResourceChange?.PhysicalResourceId)
    .filter(Boolean),
);
let text = JSON.stringify(answers, null, 2).replaceAll(account, "111122223333");
for (const id of apiIds) text = text.replaceAll(id, "abcde12345");
text = text.replace(
  /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g,
  "00000000-0000-0000-0000-000000000000",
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
      api,
      answers: JSON.parse(text),
    },
    null,
    2,
  )}\n`,
);
console.log(`recorded ${Object.keys(answers).join(", ")}`);
