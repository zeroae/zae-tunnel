// The supported update procedure, `zae-tunnel-cdk-update`, with stand-ins for CDK's
// command line and AWS's: it applies a change set only once it has read it, and stops one
// that would replace what owns a durable URL (spec #360, decision 35; ticket #370).
//
// The stand-in answers DescribeChangeSet with what CloudFormation answered on a live run,
// recorded in test/recorded/change-sets.json, and in test/recorded/nested-change-sets.json
// for a stack that nests others (their README says what ran, and how to record it again;
// #397, #403): no check here may call AWS.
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
import { App, Stack } from "aws-cdk-lib";
import { Template } from "aws-cdk-lib/assertions";
import { Broker, BrokerIssuer, Issuer } from "../dist/index.js";
import { nestedDeployment } from "./recorded/nested-app.mjs";

const UPDATE = join(import.meta.dirname, "..", "bin", "update.mjs");
const STACK = "zae-tunnel-home";
const CHANGE_SET = "zae-tunnel-update";

/** The template of a deployment with an issuer and a broker at it, as it is deployed. */
function deployed() {
  const stack = new Stack(new App(), STACK, {
    env: { account: "111122223333", region: "us-east-1" },
  });
  const issuer = new Issuer(stack, "github");
  new Broker(stack, "home", { issuer: BrokerIssuer.at(issuer.url) });
  return Template.fromStack(stack).toJSON();
}

/** The logical id of the one resource of the type. */
function idOf(template, type) {
  const found = Object.entries(template.Resources).filter(
    ([, { Type }]) => Type === type && !Type.includes("Authorizer"),
  );
  return found.map(([id]) => id);
}

/** The issuer's API: the one whose Lambda has the issuer's variables. */
function issuerApi(template) {
  const apis = idOf(template, "AWS::ApiGatewayV2::Api");
  const [api] = apis.filter((id) =>
    template.Resources[id].Properties.Name.endsWith("-issuer"),
  );
  assert.ok(api, `no issuer's API among ${apis}`);
  return api;
}

/** The broker's API: the one named for the deployment, `zae-tunnel-home`. */
function brokerApi(template) {
  const apis = idOf(template, "AWS::ApiGatewayV2::Api");
  const [api] = apis.filter(
    (id) => template.Resources[id].Properties.Name === "zae-tunnel-home",
  );
  assert.ok(api, `no broker's API among ${apis}`);
  return api;
}

const RECORDED = JSON.parse(
  readFileSync(
    join(import.meta.dirname, "recorded", "change-sets.json"),
    "utf8",
  ),
);

/**
 * What DescribeChangeSet answered for a recorded change set: `replaces`, `keeps`,
 * `removes`, `outputs` or `none`. The recording's changes are of the issuer's API; given
 * `as`, a resource of `template`, each of them is a change of that resource instead, so a
 * recorded answer stands for the same change of another API or of a Lambda.
 */
function recorded(name, { as, template } = {}) {
  const answer = structuredClone(RECORDED.answers[name]);
  if (as) {
    for (const { ResourceChange: change } of answer.Changes) {
      if (change.LogicalResourceId !== RECORDED.api) continue;
      change.LogicalResourceId = as;
      change.ResourceType = template.Resources[as].Type;
    }
  }
  return answer;
}

// One program for both commands: it logs how it was called, and answers as told.
const STAND_IN = `#!/usr/bin/env node
const { appendFileSync, mkdirSync, readFileSync, writeFileSync } = require("node:fs");
const { basename, join } = require("node:path");
const state = JSON.parse(readFileSync(process.env.STAND_IN, "utf8"));
const command = basename(process.argv[1]);
const args = process.argv.slice(2);
appendFileSync(state.log, JSON.stringify([command, ...args]) + "\\n");
const option = (name) => {
  const joined = args.find((arg) => arg.startsWith(name + "="));
  if (joined) return joined.slice(name.length + 1);
  const at = args.indexOf(name);
  return at < 0 ? undefined : args[at + 1];
};
if (command === "cdk") {
  if (option("--method") === "prepare-change-set") {
    const out = option("--output");
    mkdirSync(out, { recursive: true });
    writeFileSync(join(out, "manifest.json"), JSON.stringify(state.manifest));
    // The template the change set is made from, where the manifest names it.
    for (const artifact of Object.values(state.manifest.artifacts ?? {})) {
      const file = artifact.properties?.templateFile;
      if (file) writeFileSync(join(out, file), JSON.stringify(state.synthesized));
    }
    for (const [dir, manifest] of Object.entries(state.nested ?? {})) {
      mkdirSync(join(out, dir), { recursive: true });
      writeFileSync(join(out, dir, "manifest.json"), JSON.stringify(manifest));
      for (const artifact of Object.values(manifest.artifacts ?? {})) {
        const file = artifact.properties?.templateFile;
        if (file) {
          writeFileSync(join(out, dir, file), JSON.stringify(state.synthesized));
        }
      }
    }
  }
  process.exit(state.cdkStatus ?? 0);
}
const call = args.slice(0, 2).join(" ");
// A nested stack and its change set are asked for by their ARNs, each with its own answer.
const asked = option("--change-set-name") ?? option("--stack-name");
if (asked?.startsWith("arn:")) {
  const answer = state.byArn?.[call]?.[asked];
  if (answer === undefined) process.exit(254);
  process.stdout.write(JSON.stringify(answer));
  process.exit(0);
}
const answers = {
  "cloudformation describe-change-set": state.changeSet,
  "cloudformation get-template": { TemplateBody: state.template },
  "cloudformation delete-change-set": undefined,
};
if (!(call in answers)) {
  console.error("the stand-in has no answer for aws " + call);
  process.exit(2);
}
const answer = answers[call];
if (answer !== undefined) process.stdout.write(JSON.stringify(answer));
`;

/**
 * Runs the procedure for the stack, with DescribeChangeSet's answer as given and the
 * stack's template as deployed, and returns what it said and every call it made.
 */
function update(
  t,
  {
    changeSet,
    template = deployed(),
    synthesized = template,
    args = [],
    manifest,
    nested,
    byArn,
    stack = STACK,
  },
) {
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-cdk-update-"));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  for (const command of ["cdk", "aws"]) {
    writeFileSync(join(folder, command), STAND_IN, { mode: 0o755 });
  }
  const log = join(folder, "calls.jsonl");
  const state = join(folder, "state.json");
  writeFileSync(
    state,
    JSON.stringify({
      log,
      template,
      synthesized,
      nested,
      byArn,
      manifest: manifest ?? {
        version: "48.0.0",
        artifacts: {
          [STACK]: {
            type: "aws:cloudformation:stack",
            environment: "aws://111122223333/us-east-1",
            properties: { templateFile: `${STACK}.template.json` },
            displayName: STACK,
          },
        },
      },
      changeSet,
    }),
  );
  const ran = spawnSync(process.execPath, [UPDATE, stack, ...args], {
    env: {
      ...process.env,
      PATH: `${folder}:${process.env.PATH}`,
      STAND_IN: state,
    },
    encoding: "utf8",
  });
  const calls = existsSync(log)
    ? readFileSync(log, "utf8")
        .trim()
        .split("\n")
        .map((line) => JSON.parse(line))
    : [];
  return { ...ran, calls };
}

/** Whether a call executes a change set, by CDK's command line or by AWS's. */
const executes = ([command, ...args]) =>
  (command === "cdk" && args.includes("--method=execute-change-set")) ||
  (command === "aws" && args[1] === "execute-change-set");

// Ticket #370: an update that would replace the API that owns the issuer's URL is caught
// and stopped before anything is applied, with a message that says what depends on it.
test("an update that would replace the issuer's API is stopped, nothing is applied, and it says what depends on the URL", (t) => {
  const template = deployed();
  const api = issuerApi(template);
  // The recording is of this API, under the id the construct gives it.
  assert.equal(RECORDED.api, api);

  const ran = update(t, { template, changeSet: recorded("replaces") });

  assert.equal(ran.status, 1, ran.stderr);
  assert.deepEqual(ran.calls.filter(executes), []);
  // The change set it made is gone again, so nobody applies it by mistake.
  assert.ok(
    ran.calls.some(
      ([command, , call]) => command === "aws" && call === "delete-change-set",
    ),
    JSON.stringify(ran.calls),
  );
  assert.match(ran.stderr, new RegExp(`would replace ${api}`));
  for (const dependent of [
    /`iss` of every token/,
    /each broker/,
    /every owner/,
    /GitHub App's callback/,
    /table and its keys/,
    /Nothing was applied/,
  ]) {
    assert.match(ran.stderr, dependent);
  }
});

// Ticket #396: AWS's own address of a broker is as durable as an issuer's URL, so an update
// that would replace or remove the broker's API is stopped the same way, with what depends
// on the address.
test("an update that would replace the broker's API, or remove it, is stopped, nothing is applied, and it says what depends on the address", (t) => {
  const template = deployed();
  const api = brokerApi(template);

  for (const [changeSet, said] of [
    [recorded("replaces", { as: api, template }), `would replace ${api}`],
    [recorded("removes", { as: api, template }), `would remove ${api}`],
  ]) {
    const ran = update(t, { template, changeSet });

    assert.equal(ran.status, 1, ran.stderr);
    assert.deepEqual(ran.calls.filter(executes), []);
    assert.ok(
      ran.calls.some(
        ([command, , call]) =>
          command === "aws" && call === "delete-change-set",
      ),
      JSON.stringify(ran.calls),
    );
    assert.match(ran.stderr, new RegExp(said));
    for (const dependent of [
      /`aud` of every token/,
      /device registered through it/,
      /discovery document/,
      /Nothing was applied/,
    ]) {
      assert.match(ran.stderr, dependent);
    }
  }
});

// Ticket #396: a deployment of release 0.1.x has a broker's API with no mark, so the update
// that brings this release reads the mark in the template its change set was made from.
test("the first update of a release 0.1.x deployment, whose broker's API has no mark yet, is stopped where it would replace the API", (t) => {
  const release = JSON.parse(
    readFileSync(
      join(import.meta.dirname, "release-0.1.template.json"),
      "utf8",
    ),
  );
  const synthesized = deployed();
  const api = brokerApi(synthesized);
  assert.equal(release.Resources[api]?.Type, "AWS::ApiGatewayV2::Api");
  assert.equal(
    release.Resources[api].Metadata?.["zae-tunnel:durable"],
    undefined,
  );

  const ran = update(t, {
    template: release,
    synthesized,
    changeSet: recorded("replaces", { as: api, template: synthesized }),
  });

  assert.equal(ran.status, 1, ran.stderr);
  assert.deepEqual(ran.calls.filter(executes), []);
  assert.match(ran.stderr, new RegExp(`would replace ${api}`));
  assert.match(ran.stderr, /`aud` of every token/);
  assert.match(ran.stderr, /Nothing was applied/);
});

// A construct given another place in the app gives its API another logical id, so the
// update removes the old one. In a release 0.1.x deployment the old one has no mark, and the
// new template marks only the new id: the API it removes is known by its type and name.
test("the first update of a release 0.1.x deployment is stopped where it would remove the broker's API for one under another id", (t) => {
  const release = JSON.parse(
    readFileSync(
      join(import.meta.dirname, "release-0.1.template.json"),
      "utf8",
    ),
  );
  const moved = deployed();
  const old = brokerApi(moved);
  moved.Resources.movedApi1234ABCD = moved.Resources[old];
  delete moved.Resources[old];

  // The recording's API is added under this id too.
  const changeSet = recorded("removes", { as: old, template: release });
  assert.ok(
    changeSet.Changes.some(
      ({ ResourceChange }) =>
        ResourceChange.Action === "Add" &&
        ResourceChange.LogicalResourceId === "movedApi1234ABCD",
    ),
  );

  const ran = update(t, { template: release, synthesized: moved, changeSet });

  assert.equal(ran.status, 1, ran.stderr);
  assert.deepEqual(ran.calls.filter(executes), []);
  assert.match(ran.stderr, new RegExp(`would remove ${old}`));
  assert.match(ran.stderr, /`aud` of every token/);
});

// Ticket #370: the same procedure passes a change that keeps the API, a replacement of
// what owns no such URL among it, and applies the change set it read.
test("an update that keeps the issuer's API applies the change set it read", (t) => {
  const template = deployed();
  const api = issuerApi(template);
  const [lambda] = idOf(template, "AWS::Lambda::Function");

  const changeSet = recorded("keeps");
  assert.equal(changeSet.Changes[0].ResourceChange.LogicalResourceId, api);
  // Beside it, a replacement of the issuer's Lambda, which owns no URL, and the recorded
  // addition of an API, which ends nothing though the new template marks it, as it marks a
  // second issuer's.
  const synthesized = structuredClone(template);
  synthesized.Resources.movedApi1234ABCD = structuredClone(
    template.Resources[api],
  );
  synthesized.Resources.movedApi1234ABCD.Properties.Name = "a-second-issuer";
  changeSet.Changes.push(
    ...recorded("replaces", { as: lambda, template }).Changes,
    ...recorded("removes").Changes.filter(
      ({ ResourceChange }) => ResourceChange.Action === "Add",
    ),
  );
  assert.equal(changeSet.Changes.length, 3);

  const ran = update(t, {
    template,
    synthesized,
    args: ["-c", "team=tunnel-people", "--profile", "operator"],
    changeSet,
  });

  assert.equal(ran.status, 0, ran.stderr);
  const [prepared, ...rest] = ran.calls.filter(
    ([command]) => command === "cdk",
  );
  const assembly = prepared[prepared.indexOf("--output") + 1];
  assert.deepEqual(prepared, [
    "cdk",
    "deploy",
    STACK,
    "--exclusively",
    "--method=prepare-change-set",
    "--change-set-name",
    CHANGE_SET,
    "-c",
    "team=tunnel-people",
    "--profile",
    "operator",
    "--output",
    assembly,
  ]);
  // The assembly the change set was made from, and no other.
  assert.deepEqual(rest, [
    [
      "cdk",
      "deploy",
      STACK,
      "--exclusively",
      "--method=execute-change-set",
      "--change-set-name",
      CHANGE_SET,
      "--app",
      assembly,
      "--profile",
      "operator",
    ],
  ]);
  for (const [, ...args] of ran.calls.filter(([c]) => c === "aws")) {
    assert.notEqual(args[1], "delete-change-set");
    assert.deepEqual(args.slice(-6), [
      "--region",
      "us-east-1",
      "--profile",
      "operator",
      "--output",
      "json",
    ]);
  }
});

/** The approval policy a call of CDK's command line was given, each time it was given one. */
const policies = (call) =>
  call.flatMap((arg, at) => {
    if (arg === "--require-approval") return [call[at + 1]];
    return arg.startsWith("--require-approval=")
      ? [arg.slice("--require-approval=".length)]
      : [];
  });

// Ticket #406: CDK's command line asks to approve a change to IAM at each of the two steps,
// so the policy the operator gave holds for both.
test("the approval policy the operator gave is the execute step's too, in either form of the option", (t) => {
  for (const [args, policy] of [
    [["--require-approval", "never"], "never"],
    [["--require-approval=any-change"], "any-change"],
  ]) {
    const ran = update(t, {
      changeSet: recorded("keeps"),
      args: ["-c", "team=tunnel-people", ...args, "--profile", "operator"],
    });

    assert.equal(ran.status, 0, ran.stderr);
    const [prepared, ...rest] = ran.calls.filter(([c]) => c === "cdk");
    assert.deepEqual(policies(prepared), [policy]);
    assert.equal(rest.length, 1);
    assert.ok(executes(rest[0]), JSON.stringify(rest));
    assert.deepEqual(policies(rest[0]), [policy]);
  }
});

// The policy is for CDK's question alone: what this command stops, it stops under any.
test("an update that would replace the issuer's API is stopped though the operator gave the policy never", (t) => {
  const ran = update(t, {
    changeSet: recorded("replaces"),
    args: ["--require-approval", "never"],
  });

  assert.equal(ran.status, 1, ran.stderr);
  assert.deepEqual(ran.calls.filter(executes), []);
  assert.match(ran.stderr, /Nothing was applied/);
});

// Ticket #406: with no policy of the operator's, CDK's own holds at both steps.
test("the execute step is given no approval policy where the operator gave none", (t) => {
  const ran = update(t, {
    changeSet: recorded("keeps"),
    args: ["-c", "team=tunnel-people", "--profile", "operator"],
  });

  assert.equal(ran.status, 0, ran.stderr);
  const deploys = ran.calls.filter(([c]) => c === "cdk");
  assert.equal(deploys.filter(executes).length, 1);
  assert.deepEqual(deploys.map(policies), [[], []]);
});

// Ticket #409: CDK's `--yes` answers each of its questions, a rollback's among them, and
// given to the command it would reach the first step alone. So the command refuses each
// word CDK's command line reads as it, before it calls either command line, and passes on
// the rest. Each row is a word of the table of
// docs/research/2026-12-12-the-yes-option-of-cdk.md, which says how CDK 2.1149.0 read it:
// a few that it read as no are refused all the same, such as `--yes=false` and `-e.y`.
const YES_WORDS = [
  ["--yes", "refused"],
  ["-y", "refused"],
  ["--y", "refused"],
  ["--yes=true", "refused"],
  ["--yes=false", "refused"],
  ["-y=false", "refused"],
  ["-ey", "refused"],
  ["-ye", "refused"],
  ["-cy", "refused"],
  ["-fey", "refused"],
  ["-e5y", "refused"],
  ["-y.", "refused"],
  ["-y_", "refused"],
  ["-e_y", "refused"],
  ["-ey.", "refused"],
  ["--yes.x", "refused"],
  ["--y.x", "refused"],
  ["--no-yes.x", "refused"],
  ["--no-y.x", "refused"],
  ["-e.y", "refused"],
  ["-e-y", "refused"],
  ["-e/y", "refused"],
  ["-e:y", "refused"],
  ["-y-", "refused"],
  ["--no-yes", "passed on"],
  ["--no-y", "passed on"],
  ["-c=y", "passed on"],
  ["--no-yes=true", "passed on"],
  ["--no-y=x", "passed on"],
  ["-Y", "passed on"],
  ["--Yes", "passed on"],
  ["-e", "passed on"],
];

test("the command refuses each word CDK may read as --yes before it runs CDK or calls AWS, and passes on the rest", (t) => {
  const wrong = [];
  for (const [word, expected] of YES_WORDS) {
    const ran = update(t, {
      changeSet: recorded("keeps"),
      args: ["-c", "team=tunnel-people", word, "--profile", "operator"],
    });
    const [prepared] = ran.calls.filter(([c]) => c === "cdk");
    const got =
      ran.status === 2 &&
      ran.calls.length === 0 &&
      ran.stdout === "" &&
      ran.stderr.startsWith(
        `zae-tunnel-cdk-update: ${word} is not an option of this command, which refuses each word that CDK's command line may read as --yes.`,
      ) &&
      ran.stderr.includes("--require-approval never") &&
      ran.stderr.includes("IAM")
        ? "refused"
        : ran.status === 0 && prepared?.includes(word)
          ? "passed on"
          : `exit ${ran.status}: ${ran.stderr.trim()}`;
    if (got !== expected) wrong.push(`${word}: ${got}, expected ${expected}`);
  }
  assert.deepEqual(wrong, []);
});

// A construct whose API is given another id removes the one there and adds another, and
// CloudFormation says `Conditional` where it cannot tell before it applies the change.
// No recording holds `Conditional`: AWS's reference for ResourceChange gives it for a
// change that depends on another resource's, and none of the API's properties can, so it
// is the recorded replacement with the one value AWS's reference gives in its place.
test("an update that would remove the issuer's API, or may replace it, is stopped too", (t) => {
  const template = deployed();
  const api = issuerApi(template);
  const conditional = recorded("replaces");
  conditional.Changes[0].ResourceChange.Replacement = "Conditional";

  for (const [changeSet, said] of [
    [recorded("removes"), `would remove ${api}`],
    [conditional, `may replace ${api}`],
  ]) {
    const ran = update(t, { template, changeSet });

    assert.equal(ran.status, 1, ran.stderr);
    assert.deepEqual(ran.calls.filter(executes), []);
    assert.match(ran.stderr, new RegExp(said));
    assert.match(ran.stderr, /Nothing was applied/);
  }
});

// A change set that changes only the stack's outputs lists no resource, and CloudFormation
// makes it all the same; one it found nothing in is FAILED, with the reason CDK's command
// line reads as "no changes" (changeSetHasNoChanges, in the package aws-cdk). Only that
// one is nothing to update. Both are recorded.
test("an update that lists no resource is applied, unless CloudFormation found nothing to change", (t) => {
  const outputs = update(t, { changeSet: recorded("outputs") });
  assert.equal(outputs.status, 0, outputs.stderr);
  assert.equal(outputs.calls.filter(executes).length, 1);

  const none = update(t, { changeSet: recorded("none") });
  assert.equal(none.status, 0, none.stderr);
  assert.deepEqual(none.calls.filter(executes), []);
  assert.match(none.stdout, /has nothing to update/);

  // A failure for another reason, which no recording holds: the recorded failure with
  // other words, as a stand-in may shape a fault (CODING_STANDARDS.md).
  const refused = update(t, {
    changeSet: {
      ...recorded("none"),
      StatusReason: "Template format error: Unresolved resource dependencies",
    },
  });
  assert.equal(refused.status, 1, refused.stderr);
  assert.deepEqual(refused.calls.filter(executes), []);
  assert.match(refused.stderr, /Unresolved resource dependencies/);
});

// A stack inside a CDK Stage is in an assembly of its own, which the root names.
test("a stack inside a stage is found in its own assembly, and its change set is read and applied", (t) => {
  const stage = "Prod/Issuer";
  const ran = update(t, {
    stack: stage,
    changeSet: recorded("outputs"),
    manifest: {
      version: "48.0.0",
      artifacts: {
        "assembly-Prod": {
          type: "cdk:cloud-assembly",
          properties: { directoryName: "assembly-Prod", displayName: "Prod" },
        },
      },
    },
    nested: {
      "assembly-Prod": {
        version: "48.0.0",
        artifacts: {
          ProdIssuer1234ABCD: {
            type: "aws:cloudformation:stack",
            environment: "aws://111122223333/us-east-1",
            properties: {
              templateFile: "ProdIssuer1234ABCD.template.json",
              stackName: "Prod-Issuer",
            },
            displayName: stage,
          },
        },
      },
    },
  });

  assert.equal(ran.status, 0, ran.stderr);
  const described = ran.calls.find(
    ([command, , call]) => command === "aws" && call === "describe-change-set",
  );
  assert.equal(described[described.indexOf("--stack-name") + 1], "Prod-Issuer");
  assert.equal(ran.calls.filter(executes).length, 1);
});

const NESTED = JSON.parse(
  readFileSync(
    join(import.meta.dirname, "recorded", "nested-change-sets.json"),
    "utf8",
  ),
);

/**
 * What `update` takes to replay a recorded change set of a stack that nests others: the
 * broker's API is in a nested stack, and the issuer's in one nested in that. Each stack has
 * the template the constructs make, deployed and new, less what `change` makes of them and
 * of the recorded answers.
 */
function recordedNested(name, change = () => {}) {
  const { templates: deployed, ids } = nestedDeployment();
  assert.deepEqual(NESTED.ids, ids);
  const synthesized = structuredClone(deployed);
  const answers = structuredClone(NESTED.answers[name]);
  if (answers.movedTunnel) {
    const { Resources } = synthesized.root;
    Resources.movedTunnel = Resources[ids.tunnel];
    delete Resources[ids.tunnel];
  }
  change({ deployed, synthesized, answers, ids });
  const physical = (stack, id) =>
    NESTED.resources[stack].StackResourceSummaries.find(
      ({ LogicalResourceId }) => LogicalResourceId === id,
    ).PhysicalResourceId;
  const tunnel = physical("root", ids.tunnel);
  const byArn = {
    "cloudformation describe-change-set": {},
    "cloudformation get-template": {
      [tunnel]: { TemplateBody: deployed.tunnel },
      [physical(ids.tunnel, ids.issuer)]: { TemplateBody: deployed.issuer },
    },
    "cloudformation list-stack-resources": {
      [tunnel]: NESTED.resources[ids.tunnel],
    },
  };
  for (const [id, answer] of Object.entries(answers)) {
    if (id === "root") continue;
    const set = answer.ChangeSetId;
    const template = id === ids.issuer ? "issuer" : "tunnel";
    byArn["cloudformation describe-change-set"][set] = answer;
    byArn["cloudformation get-template"][set] = {
      TemplateBody: synthesized[template],
    };
  }
  return {
    changeSet: answers.root,
    template: deployed.root,
    synthesized: synthesized.root,
    byArn,
  };
}

/** Asserts that nothing was applied, and that the change set is deleted, by its one name. */
function stoppedWith(ran, ...said) {
  assert.equal(ran.status, 1, ran.stderr);
  assert.deepEqual(ran.calls.filter(executes), []);
  const deleted = ran.calls.filter(
    ([, , call]) => call === "delete-change-set",
  );
  assert.equal(deleted.length, 1, JSON.stringify(ran.calls));
  assert.equal(deleted[0][deleted[0].indexOf("--stack-name") + 1], STACK);
  assert.match(
    ran.stderr,
    /Nothing was applied, and the change set is deleted/,
  );
  for (const words of said) assert.ok(ran.stderr.includes(words), ran.stderr);
}

/** The nested stacks of the recording, as the command says where a resource is. */
const IN_TUNNEL = `in its nested stack ${NESTED.ids.tunnel}`;
const IN_ISSUER = `${IN_TUNNEL} > ${NESTED.ids.issuer}`;

// Ticket #403: the change set of the stack itself says of both only that the nested stack
// is changed and not replaced, so each nested stack's own change set is read, at any depth.
test("an update in which a nested stack would replace a broker's API is stopped, and it says where the API is and what depends on it", (t) => {
  const given = recordedNested("broker");
  const [{ ResourceChange: change }] = given.changeSet.Changes;
  assert.deepEqual([change.Action, change.Replacement], ["Modify", "False"]);

  stoppedWith(
    update(t, given),
    `would replace ${NESTED.ids.brokerApi} (AWS::ApiGatewayV2::Api) ${IN_TUNNEL}. `,
    "`aud` of every token",
  );
});

test("an update in which a stack nested in a nested one would replace an issuer's API is stopped, and it says where the API is and what depends on it", (t) => {
  stoppedWith(
    update(t, recordedNested("issuer")),
    `would replace ${NESTED.ids.issuerApi} (AWS::ApiGatewayV2::Api) ${IN_ISSUER}. `,
    "`iss` of every token",
  );
});

test("an update that keeps the APIs in its nested stacks is applied, and so is one beside them", (t) => {
  for (const given of [
    recordedNested("keeps"),
    recordedNested("beside"),
    // A replacement in a nested stack of what owns no such URL.
    recordedNested("broker", ({ answers, ids, deployed, synthesized }) => {
      const lambda = Object.keys(deployed.tunnel.Resources).find(
        (id) => deployed.tunnel.Resources[id].Type === "AWS::Lambda::Function",
      );
      assert.ok(synthesized.tunnel.Resources[lambda]);
      const [{ ResourceChange }] = answers[ids.tunnel].Changes;
      ResourceChange.LogicalResourceId = lambda;
      ResourceChange.ResourceType = "AWS::Lambda::Function";
    }),
  ]) {
    const ran = update(t, given);

    assert.equal(ran.status, 0, ran.stderr);
    assert.equal(ran.calls.filter(executes).length, 1);
  }
});

// A stack that is removed is named no change set, so what goes with it is read in what is
// deployed, and in what is nested there.
test("an update that would remove a nested stack is stopped for each API that goes with it, at any depth", (t) => {
  const given = recordedNested("moves");
  const removal = given.changeSet.Changes.find(
    ({ ResourceChange }) => ResourceChange.Action === "Remove",
  );
  assert.equal(removal.ResourceChange.ChangeSetId, undefined);

  stoppedWith(
    update(t, given),
    `would remove ${NESTED.ids.brokerApi} (AWS::ApiGatewayV2::Api) ${IN_TUNNEL}. `,
    `would remove ${NESTED.ids.issuerApi} (AWS::ApiGatewayV2::Api) ${IN_ISSUER}. `,
  );
});

test("an update that would remove a nested stack with no API of a broker's or an issuer's in it is applied", (t) => {
  const given = recordedNested("moves", ({ deployed, synthesized, ids }) => {
    for (const { tunnel, issuer } of [deployed, synthesized]) {
      delete tunnel.Resources[ids.brokerApi];
      delete issuer.Resources[ids.issuerApi];
    }
  });

  const ran = update(t, given);

  assert.equal(ran.status, 0, ran.stderr);
  assert.equal(ran.calls.filter(executes).length, 1);
});

// CDK's command line before 2.1124.0 makes the change set without the nested stacks', and
// a change of a nested stack then says nothing of what is replaced in it.
test("an update whose change set leaves its nested stacks out is stopped, and it says which CDK includes them", (t) => {
  const given = recordedNested("excluded");
  // CloudFormation's answer for the same replacement, less the nested change set's id.
  const included = structuredClone(NESTED.answers.broker.root.Changes);
  delete included[0].ResourceChange.ChangeSetId;
  assert.deepEqual(given.changeSet.Changes, included);

  stoppedWith(
    update(t, given),
    `${STACK}'s nested stack ${NESTED.ids.tunnel} changes`,
    "from version 2.1124.0",
    "--revert-drift",
  );
});

// A broker of release 0.1.x has an API with no mark, in a nested stack as in any: it is
// known by the new template of its own stack, or by its type and name in any stack's.
test("a release 0.1.x broker's API in a nested stack, which has no mark yet, is known by the new templates", (t) => {
  const unmarked = ({ deployed, ids }) => {
    delete deployed.tunnel.Resources[ids.brokerApi].Metadata;
  };
  stoppedWith(
    update(t, recordedNested("broker", unmarked)),
    `would replace ${NESTED.ids.brokerApi} `,
    "`aud` of every token",
  );
  stoppedWith(
    update(t, recordedNested("moves", unmarked)),
    `would remove ${NESTED.ids.brokerApi} `,
    "`aud` of every token",
  );
});

/**
 * The recorded removal of an API, here a release 0.1.x broker's at the top of its stack,
 * beside the recorded addition of a nested stack, which has the broker now.
 */
function movedIntoNested(change = () => {}) {
  const given = recordedNested("moves");
  const template = deployed();
  const api = brokerApi(template);
  delete template.Resources[api].Metadata;
  const synthesized = structuredClone(template);
  delete synthesized.Resources[api];
  const [removal] = recorded("removes", { as: api, template }).Changes;
  const addition = given.changeSet.Changes.find(
    ({ ResourceChange }) => ResourceChange.Action === "Add",
  );
  given.changeSet.Changes = [removal, addition];
  change(addition.ResourceChange);
  return { api, given: { ...given, template, synthesized } };
}

test("a release 0.1.x broker moved into a nested stack is stopped, whether or not the change set includes the nested stack", (t) => {
  const { api, given } = movedIntoNested();
  stoppedWith(
    update(t, given),
    `would remove ${api} (AWS::ApiGatewayV2::Api). `,
    "`aud` of every token",
  );

  const excluded = movedIntoNested((addition) => {
    delete addition.ChangeSetId;
  });
  stoppedWith(
    update(t, excluded.given),
    `the change set says that ${STACK}'s nested stack movedTunnel is added, and not what is in it`,
    "from version 2.1124.0",
  );
});

// The outer stack may be replaced, and with it what it nests. The new template that marks
// the API is that of the stack it is in: by its logical id, or by its name under another.
test("a release 0.1.x broker's API is known at each depth where the outer nested stack may be replaced, by its id or by its name", (t) => {
  for (const depth of ["tunnel", "issuer"]) {
    for (const [given, change] of [
      ["the same id and name", () => {}],
      [
        "another name",
        (resources, id) => {
          resources[id].Properties.Name = "renamed";
        },
      ],
      [
        "another id",
        (resources, id) => {
          resources.another = resources[id];
          delete resources[id];
        },
      ],
    ]) {
      const nested = recordedNested("issuer", (parts) => {
        const { answers, deployed, synthesized, ids } = parts;
        answers.root.Changes[0].ResourceChange.Replacement = "Conditional";
        const api = deployed.tunnel.Resources[ids.brokerApi];
        for (const templates of [deployed, synthesized]) {
          delete templates.tunnel.Resources[ids.brokerApi];
          delete templates.issuer.Resources[ids.issuerApi];
          templates[depth].Resources[ids.brokerApi] = structuredClone(api);
        }
        delete deployed[depth].Resources[ids.brokerApi].Metadata;
        change(synthesized[depth].Resources, ids.brokerApi);
      });

      const ran = update(t, nested);

      assert.equal(ran.status, 1, `${depth}, ${given}`);
      stoppedWith(
        ran,
        `may replace ${NESTED.ids.brokerApi} (AWS::ApiGatewayV2::Api) ${depth === "tunnel" ? IN_TUNNEL : IN_ISSUER}. `,
        "`aud` of every token",
      );
    }
  }
});

// A nested stack that is added ends nothing, so a first deployment needs no newer CDK.
test("an update that only adds a nested stack is applied, though its change set leaves it out", (t) => {
  const given = recordedNested("moves");
  given.changeSet.Changes = given.changeSet.Changes.filter(
    ({ ResourceChange }) => ResourceChange.Action === "Add",
  );
  delete given.changeSet.Changes[0].ResourceChange.ChangeSetId;

  const ran = update(t, given);

  assert.equal(ran.status, 0, ran.stderr);
  assert.equal(ran.calls.filter(executes).length, 1);
});

test("an update that ends a named resource of another type is applied beside a nested stack that its change set leaves out", (t) => {
  const { given } = movedIntoNested((addition) => {
    delete addition.ChangeSetId;
  });
  const [{ ResourceChange: removal }] = given.changeSet.Changes;
  const table = "aTable";
  removal.LogicalResourceId = table;
  removal.ResourceType = "AWS::DynamoDB::Table";
  given.template.Resources[table] = {
    Type: removal.ResourceType,
    Properties: { Name: "a-name" },
  };

  const ran = update(t, given);

  assert.equal(ran.status, 0, ran.stderr);
  assert.equal(ran.calls.filter(executes).length, 1);
});

// No recording holds a nested change set with no change: CloudFormation lists no nested
// stack whose own change is none (`beside`). Where it says so, in its recorded words, it is
// believed.
test("an update with a nested change set that CloudFormation found no change for is applied", (t) => {
  const given = recordedNested("broker", ({ answers, ids }) => {
    const { Status, StatusReason } = NESTED.answers.none.root;
    Object.assign(answers[ids.tunnel], { Status, StatusReason, Changes: [] });
  });

  const ran = update(t, given);

  assert.equal(ran.status, 0, ran.stderr);
  assert.equal(ran.calls.filter(executes).length, 1);
});

// Faults that no recording holds, made of the recorded answers (CODING_STANDARDS.md).
test("an update with a nested stack that cannot be read is stopped, and it says which and what to do", (t) => {
  for (const [spoil, said] of [
    [
      ({ byArn }, { ChangeSetId }) => {
        delete byArn["cloudformation describe-change-set"][ChangeSetId];
      },
      "aws cloudformation describe-change-set failed",
    ],
    [
      ({ byArn }, { ChangeSetId }) => {
        Object.assign(
          byArn["cloudformation describe-change-set"][ChangeSetId],
          {
            Status: "FAILED",
            StatusReason: "Template error",
          },
        );
      },
      "its change set is FAILED, Template error",
    ],
    [
      ({ byArn }, { ChangeSetId }) => {
        Object.assign(
          byArn["cloudformation describe-change-set"][ChangeSetId],
          {
            Status: "DELETE_PENDING",
            StatusReason: null,
          },
        );
      },
      "its change set is DELETE_PENDING. ",
    ],
    [
      ({ byArn }, { PhysicalResourceId }) => {
        delete byArn["cloudformation get-template"][PhysicalResourceId];
      },
      "aws cloudformation get-template failed",
    ],
    [
      ({ byArn }, { PhysicalResourceId }) => {
        byArn["cloudformation get-template"][PhysicalResourceId].TemplateBody =
          "Resources:\n  api:\n    Type: AWS::ApiGatewayV2::Api\n";
      },
      "its template is not JSON",
    ],
  ]) {
    const given = recordedNested("broker");
    spoil(given, given.changeSet.Changes[0].ResourceChange);

    stoppedWith(
      update(t, given),
      `${STACK}'s nested stack ${NESTED.ids.tunnel} could not be read: `,
      said,
      "npx cdk diff",
    );
  }
});

// Neither is recorded: AWS's reference for ResourceChange gives both, for what CloudFormation
// cannot tell before it applies the change.
test("an update that may replace an API in a nested stack, or the nested stack itself, is stopped too", (t) => {
  for (const change of [
    { Replacement: "Conditional" },
    { Action: "Dynamic", Replacement: undefined },
  ]) {
    const api = recordedNested("broker", ({ answers, ids }) =>
      Object.assign(answers[ids.tunnel].Changes[0].ResourceChange, change),
    );
    const stack = recordedNested("keeps", ({ answers }) =>
      Object.assign(answers.root.Changes[0].ResourceChange, change),
    );
    for (const given of [api, stack]) {
      stoppedWith(
        update(t, given),
        `may replace ${NESTED.ids.brokerApi} (AWS::ApiGatewayV2::Api) ${IN_TUNNEL}. `,
      );
    }
  }
});
