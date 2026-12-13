#!/usr/bin/env node
// Updates a deployment, the supported way: CDK's command line makes a change set and does
// not apply it, this reads the change set, and applies it only where it replaces and
// removes nothing that owns a URL the deployment cannot change. Run in the CDK app's
// folder, as `cdk deploy` is:
//
//   npx zae-tunnel-cdk-update <stack> [cdk deploy's options]
//
// It needs CDK's command line, `cdk`, and AWS's, `aws`, signed in as for `cdk deploy`.
// What owns such a URL is marked by the construct (`zae-tunnel:durable` in src/shared.ts),
// with what depends on the URL: an issuer's API and a broker's. The mark is read in the
// deployed template, where a resource the change removes is, and in the one the change set
// was made from, where a resource first marked by this update is: a release 0.1.x broker's
// API has no mark (test/release-0.1.template.json). Such a resource that the update removes
// is known by a marked one of its type and name in the new template. A change set is read
// by AWS's reference for DescribeChangeSet, as CloudFormation answered it on a live run
// (test/recorded/change-sets.json): a change of a resource that is `Remove`, or `Modify`
// with `Replacement` `True` or `Conditional`, would end the resource that is.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const PROGRAM = "zae-tunnel-cdk-update";
const DURABLE = "zae-tunnel:durable";
const CHANGE_SET = "zae-tunnel-update";

const [stack, ...options] = process.argv.slice(2);
if (stack === undefined || stack.startsWith("-")) {
  console.error(`usage: ${PROGRAM} <stack> [cdk deploy's options]`);
  process.exit(2);
}

/** The value of an option of CDK's that AWS's command line takes too. */
function option(name) {
  for (const [at, given] of options.entries()) {
    if (given === name) return options[at + 1];
    if (given.startsWith(`${name}=`)) return given.slice(name.length + 1);
  }
  return undefined;
}
const profile = option("--profile");
const approval = option("--require-approval");

/** Runs a command, with what it says shown, and stops where it fails. */
function run(command, args) {
  const ran = spawnSync(command, args, { stdio: "inherit" });
  if (ran.error) fail(`${command} did not run: ${ran.error.message}`);
  if (ran.status !== 0) process.exit(ran.status ?? 1);
}

function fail(message) {
  console.error(`${PROGRAM}: ${message}`);
  process.exit(1);
}

const assembly = mkdtempSync(join(tmpdir(), `${PROGRAM}-`));
process.on("exit", () => rmSync(assembly, { recursive: true, force: true }));

// --exclusively: the stacks it depends on are updated by their own run, each with its
// own check, and never prepared here and left unread.
run("cdk", [
  "deploy",
  stack,
  "--exclusively",
  "--method=prepare-change-set",
  "--change-set-name",
  CHANGE_SET,
  ...options,
  "--output",
  assembly,
]);

/**
 * Every stack of an assembly, and of each assembly it nests, as a stage's stacks are, each
 * with the folder of its assembly.
 */
function stacks(folder) {
  const manifest = JSON.parse(
    readFileSync(join(folder, "manifest.json"), "utf8"),
  );
  return Object.entries(manifest.artifacts ?? {}).flatMap(([id, artifact]) => {
    if (artifact.type === "cdk:cloud-assembly") {
      return stacks(join(folder, artifact.properties.directoryName));
    }
    return artifact.type === "aws:cloudformation:stack"
      ? [[id, artifact, folder]]
      : [];
  });
}

// The stack, as CloudFormation names it, and its region where the app gives one.
const found = stacks(assembly).filter(
  ([id, artifact]) => id === stack || artifact.displayName === stack,
);
if (found.length !== 1) fail(`the app has no one stack ${stack}`);
const [[id, artifact, folder]] = found;
const name = artifact.properties?.stackName ?? id;
const region = artifact.environment?.split("/").at(-1);

/** What AWS's command line answers, as JSON, or nothing where it answers nothing. */
function aws(...args) {
  const where = [
    ...(region && region !== "unknown-region" ? ["--region", region] : []),
    ...(profile ? ["--profile", profile] : []),
  ];
  const ran = spawnSync("aws", [...args, ...where, "--output", "json"], {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "inherit"],
  });
  if (ran.error) fail(`aws did not run: ${ran.error.message}`);
  if (ran.status !== 0) fail(`aws ${args.slice(0, 2).join(" ")} failed`);
  return ran.stdout.trim() === "" ? undefined : JSON.parse(ran.stdout);
}

const named = ["--stack-name", name, "--change-set-name", CHANGE_SET];
const changes = [];
let status;
let reason;
for (let next; ; ) {
  const page = aws(
    "cloudformation",
    "describe-change-set",
    ...named,
    ...(next ? ["--next-token", next] : []),
  );
  status ??= page.Status;
  reason ??= page.StatusReason;
  changes.push(...(page.Changes ?? []));
  next = page.NextToken;
  if (!next) break;
}

// A change set that lists no resource may still change the stack's outputs: only one that
// CloudFormation failed for having no change is nothing to update, by the words CDK's
// command line reads as that (changeSetHasNoChanges, in the package aws-cdk). A change set
// of outputs alone, and one with no change in the first of those words, are recorded
// (`outputs` and `none` in test/recorded/change-sets.json); the second words, for a
// template with a transform, are CDK's and were not measured.
if (status === "FAILED") {
  aws("cloudformation", "delete-change-set", ...named);
  if (
    /^(The submitted information didn't contain changes\.|No updates are to be performed\.)/.test(
      reason ?? "",
    )
  ) {
    console.log(`${PROGRAM}: ${name} has nothing to update`);
    process.exit(0);
  }
  fail(`CloudFormation made no change set for ${name}: ${reason}`);
}

/** What a change does to a resource that is there: nothing, or ends it. */
function ends({ Action, Replacement }) {
  if (Action === "Remove") return "would remove";
  if (Action !== "Modify") return undefined;
  if (Replacement === "True") return "would replace";
  if (Replacement === "Conditional") return "may replace";
  return undefined;
}

const ending = changes
  .map(({ ResourceChange }) => ResourceChange)
  .filter((change) => change && ends(change));
// Only a resource that is there can end, so the stack has a template.
const [deployed, synthesized] =
  ending.length === 0
    ? [{}, {}]
    : [
        template(aws("cloudformation", "get-template", "--stack-name", name)),
        JSON.parse(
          readFileSync(join(folder, artifact.properties.templateFile), "utf8"),
        ),
      ].map(({ Resources }) => Resources ?? {});
/** What depends on a resource's URL, as the deployed template or the new one says. */
const durable = (resource) =>
  deployed[resource]?.Metadata?.[DURABLE] ??
  synthesized[resource]?.Metadata?.[DURABLE] ??
  sameName(deployed[resource])?.Metadata?.[DURABLE];
/** The resource of the new template with a deployed one's type and name, if it has one. */
function sameName(resource) {
  const named = resource?.Properties?.Name;
  if (typeof named !== "string") return undefined;
  return Object.values(synthesized).find(
    ({ Type, Properties }) =>
      Type === resource.Type && Properties?.Name === named,
  );
}
const stopped = ending.filter(({ LogicalResourceId }) =>
  durable(LogicalResourceId),
);

if (stopped.length > 0) {
  aws("cloudformation", "delete-change-set", ...named);
  for (const change of stopped) {
    const { LogicalResourceId: resource, ResourceType: type } = change;
    console.error(
      `${PROGRAM}: this update of ${name} ${ends(change)} ${resource} (${type}). ${durable(resource)}`,
    );
  }
  fail(
    "Nothing was applied, and the change set is deleted. Read Updating in the handbook's page for operators before you change what owns the URL.",
  );
}

// The change set that was read, from the app as it was synthesised for it, under the
// approval policy the operator gave: CDK's command line asks to approve a change that
// broadens IAM at this step as well as at the first, and stops where it has no terminal to
// ask on, as a live run showed (test/recorded/approval.json).
run("cdk", [
  "deploy",
  stack,
  "--exclusively",
  "--method=execute-change-set",
  "--change-set-name",
  CHANGE_SET,
  "--app",
  assembly,
  ...(approval ? ["--require-approval", approval] : []),
  ...(profile ? ["--profile", profile] : []),
]);

/** A template, as get-template gives it: JSON parsed, or as a string. */
function template({ TemplateBody }) {
  return typeof TemplateBody === "string"
    ? JSON.parse(TemplateBody)
    : TemplateBody;
}
