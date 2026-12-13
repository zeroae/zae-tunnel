#!/usr/bin/env node
// Records when CDK's command line asks to approve a change that broadens IAM, at the two
// steps that `zae-tunnel-cdk-update` (bin/update.mjs) runs it for, with a terminal and with
// none, and writes it to approval.json beside this file, or to the file `--out` names.
// README.md beside it says what ran and when. It writes to AWS: it creates a stack of its
// own, applies changes that add an IAM role with no policy (approval-app.mjs), and deletes
// the stack, with its roles, again. Run it from the package's folder, built, on Linux, with
// CDK's command line, `cdk`, on the PATH:
//
//   node test/recorded/record-approval.mjs --profile <profile> [--out <file>]
//
// A case that did not go as it expects stops it, with nothing written. A terminal is
// util-linux's `script`, and each question on it is answered `y`.
import { spawn, spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  isDeepStrictEqual,
  parseArgs,
  stripVTControlCharacters,
} from "node:util";

const { values } = parseArgs({
  options: {
    profile: { type: "string" },
    out: {
      type: "string",
      default: join(import.meta.dirname, "approval.json"),
    },
  },
});
if (!values.profile) {
  console.error(
    "usage: record-approval.mjs --profile <profile> [--out <file>]",
  );
  process.exit(2);
}
const { profile, out } = values;
const stack = "zae-tunnel-record-approval";
const region = "us-east-1";
const UPDATE = join(import.meta.dirname, "..", "..", "bin", "update.mjs");
const APP = join(import.meta.dirname, "approval-app.mjs");
const CHANGE_SET = "zae-tunnel-update";

/** What AWS's command line answers, parsed, or nothing where it answers nothing. */
function aws(...args) {
  const ran = spawnSync(
    "aws",
    [
      ...["cloudformation", ...args, "--stack-name", stack],
      ...["--region", region, "--profile", profile, "--output", "json"],
    ],
    { encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] },
  );
  if (ran.status !== 0) throw new Error(`aws cloudformation ${args[0]} failed`);
  return ran.stdout.trim() === "" ? undefined : JSON.parse(ran.stdout);
}

/**
 * Runs a command with a terminal or with none, shows what it says, and resolves to its exit
 * status, each question it asked, and the line it stopped with for want of a terminal.
 */
function run(terminal, command, ...args) {
  const quoted = [command, ...args]
    .map((arg) => `'${arg.replaceAll("'", "'\\''")}'`)
    .join(" ");
  const child = terminal
    ? spawn("script", ["-qefc", quoted, "/dev/null"])
    : spawn(command, args, { stdio: ["ignore", "pipe", "pipe"] });
  let said = "";
  let answered = 0;
  const hear = (chunk) => {
    process.stdout.write(chunk);
    said += chunk;
    const asked = said.split("(y/n)").length - 1;
    for (; answered < asked; answered++) child.stdin?.write("y\n");
  };
  for (const stream of [child.stdout, child.stderr]) {
    stream.setEncoding("utf8");
    stream.on("data", hear);
  }
  return new Promise((resolve, reject) => {
    child.on("error", reject);
    child.on("close", (status) => {
      const text = stripVTControlCharacters(said).replaceAll("\r", "");
      resolve({
        status,
        asked: text.match(/^Stack includes .*\n.*\(y\/n\)/gm) ?? [],
        refused:
          /^.*terminal \(TTY\) is not attached.*$/m.exec(text)?.[0] ?? null,
      });
    });
  });
}

/** The options of CDK's that deploy the app with so many roles. */
const deployOptions = (roles) => [
  ...["--app", `${process.execPath} ${APP}`, "-c", `stack=${stack}`],
  ...["-c", `roles=${roles}`, "--profile", profile],
];
const update = (terminal, roles, ...options) =>
  run(
    terminal,
    process.execPath,
    UPDATE,
    stack,
    ...deployOptions(roles),
    ...options,
  );

/** What stands after a case: the stack's roles, and whether the change set is there still. */
const standing = () => ({
  roles: aws("list-stack-resources")
    .StackResourceSummaries.filter(
      ({ ResourceType }) => ResourceType === "AWS::IAM::Role",
    )
    .map(({ LogicalResourceId }) => LogicalResourceId)
    .sort(),
  changeSet: aws("list-change-sets").Summaries.some(
    ({ ChangeSetName }) => ChangeSetName === CHANGE_SET,
  ),
});

// Each case, in order, on the stack as the one before left it: what runs, and how often it
// is to ask, whether it is to be refused, and what is to stand after it.
const assembly = mkdtempSync(join(tmpdir(), "zae-tunnel-record-approval-"));
const cases = [
  {
    // What the update command ran before #406, for an operator who gave `never`: the second
    // step with no policy, after a first that asked nothing.
    command:
      "cdk deploy --method=prepare-change-set --require-approval never, then cdk deploy --method=execute-change-set",
    terminal: false,
    outcome: async () => {
      const deploy = ["deploy", stack, "--exclusively"];
      const named = ["--change-set-name", CHANGE_SET];
      const prepared = await run(
        false,
        "cdk",
        ...[...deploy, "--method=prepare-change-set", ...named],
        ...[
          ...deployOptions(1),
          "--require-approval",
          "never",
          "--output",
          assembly,
        ],
      );
      if (prepared.status !== 0) throw new Error("no change set was prepared");
      return run(
        false,
        "cdk",
        ...[...deploy, "--method=execute-change-set", ...named],
        ...["--app", assembly, "--profile", profile],
      );
    },
    expected: { asked: 0, refused: true, roles: [], changeSet: true },
  },
  {
    command: "zae-tunnel-cdk-update --require-approval never",
    terminal: false,
    outcome: () => update(false, 1, "--require-approval", "never"),
    expected: { asked: 0, refused: false, roles: ["role1"], changeSet: false },
  },
  {
    command: "zae-tunnel-cdk-update",
    terminal: false,
    outcome: () => update(false, 2),
    expected: { asked: 0, refused: true, roles: ["role1"], changeSet: false },
  },
  {
    command: "zae-tunnel-cdk-update",
    terminal: true,
    outcome: () => update(true, 2),
    expected: {
      asked: 2,
      refused: false,
      roles: ["role1", "role2"],
      changeSet: false,
    },
  },
];

const deleteStack = `aws cloudformation delete-stack --stack-name ${stack} --region ${region} --profile ${profile}`;
const recorded = [];
let failed;
try {
  aws(
    "create-stack",
    "--template-body",
    JSON.stringify({
      Resources: {
        nothing: { Type: "AWS::CloudFormation::WaitConditionHandle" },
      },
    }),
  );
} catch (error) {
  console.error(
    `record-approval.mjs: ${error.message}: where the stack ${stack} stands from an earlier run, delete it with \`${deleteStack}\` and record again; nothing was written`,
  );
  process.exit(1);
}
try {
  aws("wait", "stack-create-complete");
  for (const { command, terminal, outcome, expected } of cases) {
    console.log(`\n== ${command}, ${terminal ? "a" : "no"} terminal`);
    const result = { ...(await outcome()), ...standing() };
    const { status, asked, refused, roles, changeSet } = result;
    const went = {
      asked: asked.length,
      refused: status !== 0 && refused !== null,
      roles,
      changeSet,
    };
    if ((status !== 0) !== went.refused || !isDeepStrictEqual(went, expected)) {
      throw new Error(
        `${command} did not go as expected: ${JSON.stringify(result)}`,
      );
    }
    recorded.push({ command, terminal, ...result });
  }
} catch (error) {
  failed = error;
}
rmSync(assembly, { recursive: true, force: true });
// The stack goes whatever happened, and a failure to delete it hides no failure before it.
try {
  aws("delete-stack");
  aws("wait", "stack-delete-complete");
} catch (error) {
  console.error(
    `record-approval.mjs: the stack ${stack} may still stand (${error.message}): delete it with \`${deleteStack}\` before recording again`,
  );
  failed ??= new Error(`the stack ${stack} was not deleted`);
}
if (failed) {
  console.error(`record-approval.mjs: ${failed.message}; nothing was written`);
  process.exit(1);
}

const version = (command) =>
  spawnSync(command, ["--version"], { encoding: "utf8" })
    .stdout.trim()
    .split(" ")[0];
writeFileSync(
  out,
  `${JSON.stringify(
    {
      recorded: new Date().toISOString(),
      cdk: version("cdk"),
      cases: recorded,
    },
    null,
    2,
  )}\n`,
);
console.log(`recorded ${recorded.length} cases`);
