// The supported update procedure, `zae-tunnel-cdk-update`, with stand-ins for CDK's
// command line and AWS's: it applies a change set only once it has read it, and stops one
// that would replace what owns a durable URL (spec #360, decision 35; ticket #370).
//
// The stand-in's change sets are shaped by AWS's reference for DescribeChangeSet
// (https://docs.aws.amazon.com/AWSCloudFormation/latest/APIReference/API_DescribeChangeSet.html)
// and its ResourceChange: `Action` and `Replacement` there are what the procedure reads.
// None was recorded from a live run: no check here may call AWS.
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

/** A change of a resource, as DescribeChangeSet gives it. */
const change = (template, id, Action, Replacement) => ({
  Type: "Resource",
  ResourceChange: {
    Action,
    LogicalResourceId: id,
    ResourceType: template.Resources[id]?.Type ?? "AWS::ApiGatewayV2::Api",
    ...(Action === "Modify" ? { Replacement, Scope: ["Properties"] } : {}),
  },
});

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
 * Runs the procedure for the stack, with CloudFormation's change set as given and the
 * stack's template as deployed, and returns what it said and every call it made.
 */
function update(
  t,
  {
    changes,
    template = deployed(),
    synthesized = template,
    args = [],
    manifest,
    nested,
    changeSet = {},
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
      changeSet: {
        ChangeSetName: CHANGE_SET,
        StackName: STACK,
        Status: "CREATE_COMPLETE",
        ExecutionStatus: "AVAILABLE",
        Changes: changes,
        ...changeSet,
      },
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

  const ran = update(t, {
    template,
    changes: [change(template, api, "Modify", "True")],
  });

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

  for (const [changes, said] of [
    [[change(template, api, "Modify", "True")], `would replace ${api}`],
    [
      [change(template, api, "Remove"), change(template, "Renamed", "Add")],
      `would remove ${api}`,
    ],
  ]) {
    const ran = update(t, { template, changes });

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
    changes: [change(synthesized, api, "Modify", "True")],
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

  const ran = update(t, {
    template: release,
    synthesized: moved,
    changes: [
      change(release, old, "Remove"),
      change(moved, "movedApi1234ABCD", "Add"),
    ],
  });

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

  const ran = update(t, {
    template,
    args: ["-c", "team=tunnel-people", "--profile", "operator"],
    changes: [
      change(template, api, "Modify", "False"),
      change(template, lambda, "Modify", "True"),
      change(template, "Added", "Add"),
    ],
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

// A construct whose API is given another id removes the one there and adds another, and
// CloudFormation says `Conditional` where it cannot tell before it applies the change.
test("an update that would remove the issuer's API, or may replace it, is stopped too", (t) => {
  const template = deployed();
  const api = issuerApi(template);

  for (const [changes, said] of [
    [
      [change(template, api, "Remove"), change(template, "Renamed", "Add")],
      `would remove ${api}`,
    ],
    [[change(template, api, "Modify", "Conditional")], `may replace ${api}`],
  ]) {
    const ran = update(t, { template, changes });

    assert.equal(ran.status, 1, ran.stderr);
    assert.deepEqual(ran.calls.filter(executes), []);
    assert.match(ran.stderr, new RegExp(said));
    assert.match(ran.stderr, /Nothing was applied/);
  }
});

// A change set that changes only the stack's outputs lists no resource, and CloudFormation
// makes it all the same; one it found nothing in is FAILED, with the reason CDK's command
// line reads as "no changes" (changeSetHasNoChanges, in the package aws-cdk). Only that
// one is nothing to update.
test("an update that lists no resource is applied, unless CloudFormation found nothing to change", (t) => {
  const outputs = update(t, { changes: [] });
  assert.equal(outputs.status, 0, outputs.stderr);
  assert.equal(outputs.calls.filter(executes).length, 1);

  const none = update(t, {
    changes: [],
    changeSet: {
      Status: "FAILED",
      ExecutionStatus: "UNAVAILABLE",
      StatusReason:
        "The submitted information didn't contain changes. Submit different information to create a change set.",
    },
  });
  assert.equal(none.status, 0, none.stderr);
  assert.deepEqual(none.calls.filter(executes), []);
  assert.match(none.stdout, /has nothing to update/);

  const refused = update(t, {
    changes: [],
    changeSet: {
      Status: "FAILED",
      ExecutionStatus: "UNAVAILABLE",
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
    changes: [],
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
