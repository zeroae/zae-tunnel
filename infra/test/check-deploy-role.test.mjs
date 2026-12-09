// That the deploy role's stack, which is deployed by hand, is found out of date before a
// release needs it (#275).
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { App } from "aws-cdk-lib";
import { githubActions } from "../github-actions.ts";

const ACCOUNT = "123456789012";
const STACK = "zae-tunnel-github-actions";
const DEPLOY = `pnpm --filter ./infra run cdk deploy ${STACK} --profile <your profile>`;

/**
 * The stack's template as `cdk synth` writes it into an assembly, with the account the
 * CLI is signed in to, as a deploy by hand has it, or with none, as a build has it.
 */
function synthesized(folder, account) {
  const before = process.env.CDK_DEFAULT_ACCOUNT;
  if (account) process.env.CDK_DEFAULT_ACCOUNT = account;
  else delete process.env.CDK_DEFAULT_ACCOUNT;
  try {
    const app = new App({
      outdir: folder,
      analyticsReporting: true,
      context: { "aws:cdk:enable-path-metadata": true },
    });
    githubActions(app);
    app.synth();
  } finally {
    if (before === undefined) delete process.env.CDK_DEFAULT_ACCOUNT;
    else process.env.CDK_DEFAULT_ACCOUNT = before;
  }
  return JSON.parse(
    readFileSync(join(folder, `${STACK}.template.json`), "utf8"),
  );
}

/**
 * Runs the check on an assembly that a build made, against a stand-in of AWS's command
 * line that prints what it was given and answers `live` as the stack's template, or that
 * there is no such stack; with `refuse`, CDK's deploy role refuses to be assumed, and
 * with `signedOut`, the job has no credentials at all.
 */
async function check(t, live, { refuse = false, signedOut = false } = {}) {
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-deploy-role-"));
  t.after(() => rmSync(folder, { recursive: true }));
  const assembly = join(folder, "cdk.out");
  synthesized(assembly, undefined);
  if (live) writeFileSync(join(folder, "live.json"), JSON.stringify(live));
  writeFileSync(join(folder, "log"), "");
  const aws = join(folder, "aws");
  writeFileSync(
    aws,
    `#!/usr/bin/env bash
echo "$*" >>"$STAND_IN_LOG"
case "$1 $2" in
  "sts get-caller-identity")
    if [[ -n "$STAND_IN_SIGNED_OUT" ]]; then
      echo "Unable to locate credentials." >&2
      exit 253
    fi
    echo ${ACCOUNT} ;;
  "sts assume-role")
    if [[ -n "$STAND_IN_REFUSE" ]]; then
      echo "An error occurred (AccessDenied) when calling the AssumeRole operation: not authorized to perform sts:AssumeRole" >&2
      exit 254
    fi
    [[ "$*" == *"--role-arn arn:aws:iam::${ACCOUNT}:role/cdk-hnb659fds-deploy-role-${ACCOUNT}-us-east-1 "* ]] || exit 3
    printf 'the-key\\tthe-secret\\tthe-token\\n' ;;
  "cloudformation get-template")
    [[ "$AWS_ACCESS_KEY_ID $AWS_SECRET_ACCESS_KEY $AWS_SESSION_TOKEN" == "the-key the-secret the-token" ]] || exit 4
    [[ "$*" == *"--stack-name ${STACK} "* && "$*" == *"--template-stage Original "* ]] || exit 5
    if [[ -f "$STAND_IN_LIVE" ]]; then cat "$STAND_IN_LIVE"; else
      echo "An error occurred (ValidationError) when calling the GetTemplate operation: Stack with id ${STACK} does not exist" >&2
      exit 254
    fi ;;
  *) exit 2 ;;
esac
`,
    { mode: 0o755 },
  );
  const program = join(import.meta.dirname, "..", "check-deploy-role.ts");
  const result = await new Promise((resolve) => {
    execFile(
      process.execPath,
      [program, assembly],
      {
        env: {
          PATH: `${folder}:${process.env.PATH}`,
          AWS_REGION: "us-east-1",
          STAND_IN_LOG: join(folder, "log"),
          STAND_IN_LIVE: join(folder, "live.json"),
          ...(refuse ? { STAND_IN_REFUSE: "1" } : {}),
          ...(signedOut ? { STAND_IN_SIGNED_OUT: "1" } : {}),
        },
      },
      (error, stdout, stderr) =>
        resolve({ code: error?.code ?? 0, text: stdout + stderr }),
    );
  });
  return { ...result, log: readFileSync(join(folder, "log"), "utf8") };
}

test("the stack as a deploy by hand left it is what infra/github-actions.ts makes, read as CDK's deploy role", async (t) => {
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-deployed-"));
  t.after(() => rmSync(folder, { recursive: true }));
  const live = synthesized(folder, ACCOUNT);
  // A deploy by hand names the account itself where a build has its reference.
  assert.match(JSON.stringify(live), new RegExp(ACCOUNT));

  const { code, text, log } = await check(t, live);
  assert.equal(code, 0, text);
  assert.match(
    text,
    new RegExp(`${STACK} is what infra/github-actions.ts makes`),
  );
  // The GitHub Actions role may only assume the roles `cdk bootstrap` made
  // (infra/github-actions.ts), so it reads the stack as CDK's deploy role.
  assert.match(
    log,
    /^cloudformation get-template --stack-name zae-tunnel-github-actions /m,
  );
});

// The role's trust without the statement that lets in a release, as a deploy by hand
// from before infra/github-actions.ts had it leaves the stack.
test("a stack deployed before a change to its role fails the check, which names the stack, the resource and the deploy command", async (t) => {
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-deployed-"));
  t.after(() => rmSync(folder, { recursive: true }));
  const live = synthesized(folder, ACCOUNT);
  const trust =
    live.Resources.Deploy7B206E61.Properties.AssumeRolePolicyDocument;
  const releases = trust.Statement.filter((statement) =>
    JSON.stringify(statement).includes("release.yml"),
  );
  assert.equal(releases.length, 1);
  trust.Statement = trust.Statement.filter((it) => !releases.includes(it));

  const { code, text } = await check(t, live);
  assert.equal(code, 1, text);
  assert.equal(
    text,
    `::error::The stack ${STACK}, which is deployed by hand, is not what infra/github-actions.ts makes (the resource Deploy7B206E61). Deploy it, as infra/README.md says: ${DEPLOY}\n`,
  );
  assert.doesNotMatch(text, new RegExp(ACCOUNT));
});

test("a stack that cannot be read, as one never deployed, fails the check, which names the stack and the deploy command", async (t) => {
  const { code, text } = await check(t, undefined);
  assert.equal(code, 1, text);
  assert.match(
    text,
    new RegExp(
      `^::error::The stack ${STACK}, which is deployed by hand, could not be read\\. Deploy it, as infra/README\\.md says: ${DEPLOY.replace(/[|<>.]/g, "\\$&")}$`,
      "m",
    ),
  );
  // And AWS's own answer, beside it.
  assert.match(text, /Stack with id zae-tunnel-github-actions does not exist/);
});

// The policy that lets the GitHub Actions role assume CDK's roles is the stack's own
// (infra/github-actions.ts), so a stale stack can refuse that too.
test("a stack whose role may not assume CDK's deploy role fails the check, which names the stack and the deploy command", async (t) => {
  const { code, text } = await check(t, undefined, { refuse: true });
  assert.equal(code, 1, text);
  assert.match(
    text,
    new RegExp(
      `^::error::The stack ${STACK}, which is deployed by hand, could not be read\\. Deploy it, as infra/README\\.md says: ${DEPLOY.replace(/[|<>.]/g, "\\$&")}$`,
      "m",
    ),
  );
  assert.match(text, /not authorized to perform sts:AssumeRole/);
});

// AWS's command line decodes a JSON template and leaves any other, as YAML, as its text.
test("a stack whose template is not JSON fails the check, which names the stack and the deploy command", async (t) => {
  const { code, text } = await check(t, "Resources: {}\n");
  assert.equal(code, 1, text);
  assert.match(
    text,
    new RegExp(
      `^::error::The stack ${STACK}, which is deployed by hand, is not what infra/github-actions\\.ts makes \\(the resource .*\\)\\. Deploy it, as infra/README\\.md says: ${DEPLOY.replace(/[|<>.]/g, "\\$&")}$`,
      "m",
    ),
  );
});

// A job with no credentials of its own has nothing to say about the stack.
test("a job with no credentials fails the check without blaming the stack", async (t) => {
  const { code, text } = await check(t, undefined, { signedOut: true });
  assert.notEqual(code, 0, text);
  assert.match(text, /Unable to locate credentials/);
  assert.doesNotMatch(text, /::error::The stack/);
});
