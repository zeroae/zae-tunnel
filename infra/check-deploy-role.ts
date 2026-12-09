// Checks that the stack of the role GitHub Actions deploys with, which is deployed by
// hand (infra/README.md), is what infra/github-actions.ts makes, so that a role left
// behind by a change is found before a release needs it (#275):
//
//   node check-deploy-role.ts <the assembly a build made>
//
// Signed in as GitHub Actions' deploy role, which may only assume the roles that
// `cdk bootstrap` made, with the default qualifier (infra/github-actions.ts). It reads
// the stack as CDK's deploy role, as infra/stack-updated.sh does. AWS_REGION is the one
// configure-aws-credentials sets. It prints which of the stack's resources and outputs
// differ, and none of their contents, which hold the account's id.
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { isDeepStrictEqual } from "node:util";

const STACK = "zae-tunnel-github-actions";
const DEPLOY = `pnpm --filter ./infra run cdk deploy ${STACK} --profile <your profile>`;

const [assembly] = process.argv.slice(2);
const region = process.env.AWS_REGION;
if (!assembly || !region) {
  console.error(
    "usage: AWS_REGION=<region> node check-deploy-role.ts <cdk.out>",
  );
  process.exit(2);
}

function fail(why: string): never {
  console.log(
    `::error::The stack ${STACK}, which is deployed by hand, ${why}. Deploy it, as infra/README.md says: ${DEPLOY}`,
  );
  process.exit(1);
}

const aws = (args: string[], env: NodeJS.ProcessEnv = process.env) =>
  execFileSync("aws", args, {
    encoding: "utf8",
    env,
    stdio: ["ignore", "pipe", "inherit"],
  }).trim();

type Template = {
  Resources?: Record<string, { Metadata?: unknown }>;
  Outputs?: Record<string, unknown>;
};

const expected: Template = JSON.parse(
  readFileSync(join(assembly, `${STACK}.template.json`), "utf8"),
);

// Who the job is says nothing of the stack, and fails only with the job's own sign-in.
const account = aws([
  "sts",
  "get-caller-identity",
  "--query",
  "Account",
  "--output",
  "text",
]);
// The assume is in the try with the read: the policy that lets this role assume CDK's
// is the stack's own, so a stale stack can refuse either.
let body: unknown;
try {
  const [key, secret, token] = aws([
    "sts",
    "assume-role",
    "--role-arn",
    `arn:aws:iam::${account}:role/cdk-hnb659fds-deploy-role-${account}-${region}`,
    "--role-session-name",
    "zae-tunnel-deploy-role-check",
    "--duration-seconds",
    "900",
    "--query",
    "Credentials.[AccessKeyId,SecretAccessKey,SessionToken]",
    "--output",
    "text",
  ]).split("\t");
  body = JSON.parse(
    aws(
      [
        "cloudformation",
        "get-template",
        "--stack-name",
        STACK,
        "--region",
        region,
        "--template-stage",
        "Original",
        "--query",
        "TemplateBody",
        "--output",
        "json",
      ],
      {
        ...process.env,
        AWS_ACCESS_KEY_ID: key,
        AWS_SECRET_ACCESS_KEY: secret,
        AWS_SESSION_TOKEN: token,
      },
    ),
  );
} catch {
  fail("could not be read");
}
// The command line decodes a JSON template, as a deploy by CDK leaves it, and gives any
// other as its text, which then differs on every resource.
const live = (body && typeof body === "object" ? body : {}) as Template;

/**
 * A template's references to the account, its partition and its region, and the joins
 * of them, as their values: a deploy by hand, signed in, names the account where a
 * build, signed in nowhere, refers to it.
 */
function resolved(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(resolved);
  if (value === null || typeof value !== "object") return value;
  const entries = Object.entries(value);
  if (entries.length === 1) {
    const [[name, argument]] = entries;
    const pseudo: Record<string, string> = {
      "AWS::AccountId": account,
      "AWS::Partition": "aws",
      "AWS::Region": region as string,
    };
    if (name === "Ref" && typeof argument === "string" && argument in pseudo)
      return pseudo[argument];
    if (name === "Fn::Join" && Array.isArray(argument)) {
      const [separator, parts] = argument as [string, unknown[]];
      const values = (parts as unknown[]).map(resolved);
      if (values.every((part) => typeof part === "string"))
        return values.join(separator);
      return { [name]: [separator, values] };
    }
  }
  return Object.fromEntries(entries.map(([k, v]) => [k, resolved(v)]));
}

/**
 * What a deploy would change of the role, its policy and their outputs: the resources
 * without CDK's own record of its version and their paths in the app, which change with
 * the CDK's version and change nothing deployed.
 */
function deployed(template: Template) {
  const resources = Object.fromEntries(
    Object.entries(template.Resources ?? {})
      .filter(([id]) => id !== "CDKMetadata")
      .map(([id, { Metadata: _, ...resource }]) => [id, resolved(resource)]),
  );
  const outputs = resolved(template.Outputs ?? {}) as Record<string, unknown>;
  return { resources, outputs };
}

const want = deployed(expected);
const have = deployed(live);
const differ = (kind: "resources" | "outputs") =>
  [...new Set([...Object.keys(want[kind]), ...Object.keys(have[kind])])]
    .filter((id) => !isDeepStrictEqual(want[kind][id], have[kind][id]))
    .sort();
const resources = differ("resources");
const outputs = differ("outputs");
if (resources.length + outputs.length > 0) {
  fail(
    `is not what infra/github-actions.ts makes (${[
      ...resources.map((id) => `the resource ${id}`),
      ...outputs.map((id) => `the output ${id}`),
    ].join(", ")})`,
  );
}
console.log(`${STACK} is what infra/github-actions.ts makes`);
