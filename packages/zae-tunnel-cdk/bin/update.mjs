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
//
// A nested stack's changes are in a change set of its own, which the one it is nested in
// names, and which is read the same way, at every depth (#403); test/recorded/README.md has
// what CloudFormation answers for them. Where none is named, the update is stopped, since
// the change of the nested stack itself says nothing of what is replaced in it: CDK's
// command line includes nested stacks from 2.1124.0, and not with --revert-drift. A nested
// stack that the update removes is named none either, and ends with everything in it. To
// refuse every stack that nests another would be less to keep, and would leave a deployment
// with a nested stack of any kind with `cdk deploy`, which checks nothing.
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
function ask(...args) {
  const where = [
    ...(region && region !== "unknown-region" ? ["--region", region] : []),
    ...(profile ? ["--profile", profile] : []),
  ];
  const ran = spawnSync("aws", [...args, ...where, "--output", "json"], {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "inherit"],
  });
  if (ran.error) throw new Error(`aws did not run: ${ran.error.message}`);
  if (ran.status !== 0) {
    throw new Error(`aws ${args.slice(0, 2).join(" ")} failed`);
  }
  return ran.stdout.trim() === "" ? undefined : JSON.parse(ran.stdout);
}

/** What a call gives, or a stop where it fails. */
function orFail(call) {
  try {
    return call();
  } catch (error) {
    return fail(error.message);
  }
}

const named = ["--stack-name", name, "--change-set-name", CHANGE_SET];

/** What CloudFormation answers for a change set, with the changes of all its pages. */
function described(...which) {
  const changes = [];
  let first;
  for (let next; ; ) {
    const page = ask(
      "cloudformation",
      "describe-change-set",
      ...which,
      ...(next ? ["--next-token", next] : []),
    );
    first ??= page;
    for (const { ResourceChange } of page.Changes ?? []) {
      if (ResourceChange) changes.push(ResourceChange);
    }
    next = page.NextToken;
    if (!next) return { ...first, changes };
  }
}

// A change set that lists no resource may still change the stack's outputs: only one that
// CloudFormation failed for having no change is nothing to update, by the words CDK's
// command line reads as that (changeSetHasNoChanges, in the package aws-cdk). A change set
// of outputs alone, and one with no change in the first of those words, are recorded
// (`outputs` and `none` in test/recorded/change-sets.json); the second words, for a
// template with a transform, are CDK's and were not measured.
const NO_CHANGE =
  /^(The submitted information didn't contain changes\.|No updates are to be performed\.)/;

const deleteChangeSet = () =>
  orFail(() => ask("cloudformation", "delete-change-set", ...named));

const top = orFail(() => described(...named));
if (top.Status === "FAILED") {
  deleteChangeSet();
  if (NO_CHANGE.test(top.StatusReason ?? "")) {
    console.log(`${PROGRAM}: ${name} has nothing to update`);
    process.exit(0);
  }
  fail(
    `CloudFormation made no change set for ${name}: ${top.StatusReason ?? ""}`,
  );
}

/**
 * Says why, deletes the change set, with those of the nested stacks, and stops with what to
 * do then.
 */
function stop(why, then) {
  for (const line of why) console.error(`${PROGRAM}: ${line}`);
  deleteChangeSet();
  fail(`Nothing was applied, and the change set is deleted. ${then}`);
}

/**
 * What a change does to a resource that is there: nothing, or ends it. AWS's reference
 * gives `Dynamic` for an action that CloudFormation cannot tell before it applies it.
 */
function ends({ Action, Replacement }) {
  if (Action === "Remove") return "would remove";
  if (Action === "Dynamic") return "may replace";
  if (Action !== "Modify") return undefined;
  if (Replacement === "True") return "would replace";
  if (Replacement === "Conditional") return "may replace";
  return undefined;
}

const NESTED = "AWS::CloudFormation::Stack";

/** The resources of a template, as get-template gives it: JSON parsed, or as a string. */
function resources(...which) {
  const { TemplateBody } = ask("cloudformation", "get-template", ...which);
  if (typeof TemplateBody !== "string") return TemplateBody.Resources ?? {};
  try {
    return JSON.parse(TemplateBody).Resources ?? {};
  } catch {
    throw new Error("its template is not JSON, as CDK's are");
  }
}

/** A stack of the update, as the operator finds it: by the ids it is nested under. */
const called = (path) =>
  path.length === 0 ? name : `${name}'s nested stack ${path.join(" > ")}`;

/** What is read of a stack, once, where it is asked for. */
function reader(path, read) {
  let kept;
  return () => {
    try {
      kept ??= read();
    } catch (error) {
      throw new Error(`${called(path)} could not be read: ${error.message}`);
    }
    return kept;
  };
}

/** Stops for a nested stack whose change names no change set. */
function notIncluded(path) {
  stop(
    [
      `the change set says that ${called(path)} changes, and not what would change in it, so an API in it whose URL the deployment cannot change may be replaced.`,
    ],
    "CDK's command line includes nested stacks in a change set from version 2.1124.0, and never with --revert-drift: update the app's `aws-cdk`, or leave that option out, and run this again.",
  );
}

/** A nested stack's change set, where CloudFormation made it. */
function complete(answer) {
  if (answer.Status === "CREATE_COMPLETE") return answer;
  throw new Error(`its change set is ${answer.Status}`);
}

// Every stack of the update, the nested ones after the one they are nested in: the path to
// it, the changes that are read in it, and its resources, as deployed and in the template
// its change set was made from.
const updated = [];
function follow(stack) {
  updated.push(stack);
  for (const change of stack.changes) {
    // A nested stack that is removed is named no change set, and has no new template.
    if (change.ResourceType !== NESTED || change.Action === "Remove") continue;
    const path = [...stack.path, change.LogicalResourceId];
    const set = change.ChangeSetId;
    // One that is added ends nothing, so only its template may be asked for.
    const adds = change.Action === "Add" || change.Action === "Import";
    if (!set && !adds) notIncluded(path);
    const answer = set
      ? reader(path, () => complete(described("--change-set-name", set)))()
      : { changes: [] };
    follow({
      path,
      // What ends with the nested stack is found in what is deployed (`within`, below).
      changes: ends(change) ? [] : answer.changes,
      deployed: reader(path, () => resources("--stack-name", answer.StackId)),
      synthesized: set
        ? reader(path, () => resources("--change-set-name", set))
        : () => notIncluded(path),
    });
  }
}

/** The resource of any new template with a deployed one's type and name, if one has it. */
function sameName(resource) {
  const named = resource?.Properties?.Name;
  if (typeof named !== "string") return undefined;
  for (const { synthesized } of updated) {
    const found = Object.values(synthesized()).find(
      ({ Type, Properties }) =>
        Type === resource.Type && Properties?.Name === named,
    );
    if (found?.Metadata?.[DURABLE]) return found;
  }
  return undefined;
}

/** What depends on a deployed resource's URL, by its own mark or its like's. */
const marked = (resource) =>
  resource?.Metadata?.[DURABLE] ?? sameName(resource)?.Metadata?.[DURABLE];

/** Each resource with such a URL that goes with a nested stack, and with what it nests. */
function within(path, id) {
  const deployed = reader(path, () => resources("--stack-name", id))();
  let listed;
  return Object.entries(deployed).flatMap(([resource, { Type, ...rest }]) => {
    if (Type !== NESTED) {
      const depends = marked({ Type, ...rest });
      return depends ? [{ path, resource, type: Type, depends }] : [];
    }
    listed ??= reader(path, () =>
      ask("cloudformation", "list-stack-resources", "--stack-name", id),
    )().StackResourceSummaries;
    // One that a condition left out of the stack is not listed.
    const nested = listed.find(
      ({ LogicalResourceId }) => LogicalResourceId === resource,
    )?.PhysicalResourceId;
    return nested ? within([...path, resource], nested) : [];
  });
}

/** Each resource that owns such a URL and that the update would end, in any stack. */
function ended() {
  return updated.flatMap(({ path, changes, deployed, synthesized }) =>
    changes.filter(ends).flatMap((change) => {
      const { LogicalResourceId: resource, ResourceType: type } = change;
      if (type === NESTED) {
        return within([...path, resource], change.PhysicalResourceId).map(
          (found) => ({ ...found, does: ends(change) }),
        );
      }
      // Only a resource that is there can end, so the stack has a template.
      const depends =
        deployed()[resource]?.Metadata?.[DURABLE] ??
        synthesized()[resource]?.Metadata?.[DURABLE] ??
        marked(deployed()[resource]);
      return depends
        ? [{ path, resource, type, depends, does: ends(change) }]
        : [];
    }),
  );
}

let stopped;
try {
  follow({
    path: [],
    changes: top.changes,
    deployed: reader([], () => resources("--stack-name", name)),
    synthesized: reader([], () => {
      const file = join(folder, artifact.properties.templateFile);
      return JSON.parse(readFileSync(file, "utf8")).Resources ?? {};
    }),
  });
  stopped = ended();
} catch (error) {
  stop(
    [
      `${error.message}. So it is not known whether the update replaces an API whose URL the deployment cannot change.`,
    ],
    "Run this again. Where it still cannot be read, as a template that is not JSON cannot, see what the update replaces with `npx cdk diff`, and apply it with `npx cdk deploy`, which checks none of this.",
  );
}
if (stopped.length > 0) {
  stop(
    stopped.map(
      ({ path, resource, type, depends, does }) =>
        `this update of ${name} ${does} ${resource} (${type})${path.length > 0 ? ` in its nested stack ${path.join(" > ")}` : ""}. ${depends}`,
    ),
    "Read Updating in the handbook's page for operators before you change what owns the URL.",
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
