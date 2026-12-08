// Each app of the example synthesises with no AWS. It is run as the CDK CLI runs it,
// the program with CDK_OUTDIR set, where the app writes its templates; not through the
// CLI itself, which gathers the account from AWS's credentials to give the app
// CDK_DEFAULT_ACCOUNT, as https://docs.aws.amazon.com/cdk/v2/guide/environments.html
// says. Measured with the pinned CLI, 2.1149.0, on 2026-12-07: run by
// `cdk synth --debug`, a program saw CDK_OUTDIR set, and with no credentials the CLI
// logged "Unable to determine the default AWS account (CredentialsProviderError)".
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const folder = join(import.meta.dirname, "..");

/**
 * The template of the app's one stack, `stack`, synthesised with no AWS credentials or
 * profile, and with none of the CDK's variables of the shell that runs the test, such as
 * its context.
 */
function synthesise(t, app, stack = "zae-tunnel-home") {
  const out = mkdtempSync(join(tmpdir(), "zae-tunnel-cdk-example-"));
  t.after(() => rmSync(out, { recursive: true, force: true }));
  const env = Object.fromEntries(
    Object.entries(process.env).filter(
      ([name]) => !name.startsWith("AWS_") && !name.startsWith("CDK_"),
    ),
  );
  execFileSync(process.execPath, [app], {
    cwd: folder,
    env: { ...env, CDK_OUTDIR: out },
    stdio: ["ignore", "inherit", "inherit"],
  });
  return JSON.parse(readFileSync(join(out, `${stack}.template.json`), "utf8"));
}

const all = (template, type) =>
  Object.values(template.Resources)
    .filter(({ Type }) => Type === type)
    .map(({ Properties }) => Properties);

function only(template, type) {
  const found = all(template, type);
  assert.equal(found.length, 1, `${found.length} of ${type}`);
  return found[0];
}

test("the app the CDK CLI runs is the deployment with no settings", () => {
  const { app } = JSON.parse(readFileSync(join(folder, "cdk.json"), "utf8"));
  assert.equal(app, "node home.ts");
});

test("home.ts deploys a broker named for its id, and gives its URL", (t) => {
  const template = synthesise(t, "home.ts");
  assert.equal(
    only(template, "AWS::Lambda::Function").FunctionName,
    "zae-tunnel-home-broker",
  );
  assert.ok(template.Outputs?.BrokerUrl, "home.ts gives no BrokerUrl");
  for (const role of all(template, "AWS::IAM::Role")) {
    assert.equal(role.RoleName, undefined);
    assert.equal(role.PermissionsBoundary, undefined);
  }
});

test("page-origins.ts lets the page sign in and call the broker", (t) => {
  const template = synthesise(t, "page-origins.ts");
  // Cognito sends the browser back to the page after a sign-in and after a sign-out.
  const client = only(template, "AWS::Cognito::UserPoolClient");
  assert.ok(
    client.CallbackURLs?.includes("https://app.example.com/"),
    "the page is no sign-in address",
  );
  assert.ok(
    client.LogoutURLs?.includes("https://app.example.com/"),
    "the page is no sign-out address",
  );
  assert.deepEqual(
    only(template, "AWS::ApiGatewayV2::Api").CorsConfiguration?.AllowOrigins,
    ["https://app.example.com"],
  );
});

test("iam-names.ts names both roles and policies by the format, with the boundary", (t) => {
  const template = synthesise(t, "iam-names.ts");
  const names = (type, key) =>
    all(template, type)
      .map((properties) => properties[key])
      .sort();
  const expected = [
    "PowerUserPB-zae-tunnel-home-broker-us-east-1",
    "PowerUserPB-zae-tunnel-home-node-us-east-1",
  ];
  assert.deepEqual(names("AWS::IAM::Role", "RoleName"), expected);
  assert.deepEqual(
    names("AWS::IAM::ManagedPolicy", "ManagedPolicyName"),
    expected,
  );
  for (const role of all(template, "AWS::IAM::Role")) {
    assert.match(
      JSON.stringify(role.PermissionsBoundary),
      /:policy\/MyBoundary"/,
    );
  }
});

test("domains.ts serves the broker at its own name, with an alias record for it", (t) => {
  const template = synthesise(t, "domains.ts");
  assert.equal(
    only(template, "AWS::ApiGatewayV2::DomainName").DomainName,
    "tunnel.example.com",
  );
  const record = only(template, "AWS::Route53::RecordSet");
  assert.equal(record.Name, "tunnel.example.com.");
  assert.equal(record.Type, "A");
  assert.ok(record.AliasTarget, "the record is no alias");
});

test("try.ts, the walk's app, is a disposable deployment named try that gives its URL", (t) => {
  const template = synthesise(t, "try.ts", "zae-tunnel-try");
  assert.equal(
    only(template, "AWS::Lambda::Function").FunctionName,
    "zae-tunnel-try-broker",
  );
  assert.ok(template.Outputs?.BrokerUrl, "try.ts gives no BrokerUrl");
  // A disposable deployment's tables are deleted with it (reference/construct.md#disposable).
  for (const resource of Object.values(template.Resources))
    if (resource.Type === "AWS::DynamoDB::Table")
      assert.equal(resource.DeletionPolicy, "Delete");
});

test("github-app.ts deploys the registered page without any Cognito resources", (t) => {
  const template = synthesise(t, "github-app.ts", "zae-tunnel-engineering");
  assert.doesNotMatch(JSON.stringify(template), /cognito/i);
  const api = only(template, "AWS::ApiGatewayV2::Api");
  assert.deepEqual(api.CorsConfiguration.AllowOrigins, [
    "https://app.example.com",
  ]);
  const functions = all(template, "AWS::Lambda::Function").map(
    (f) => f.Environment.Variables,
  );
  const bridge = functions.find((v) => v.ORGANIZATION === "example-org");
  assert.deepEqual(
    JSON.parse(bridge.PAGE_ORIGINS),
    api.CorsConfiguration.AllowOrigins,
  );
  assert.deepEqual(JSON.parse(bridge.PAGE_REDIRECTS), [
    "https://app.example.com/",
  ]);
  assert.ok(functions.some((v) => v.ZAE_TUNNEL_GITHUB_APP === "true"));
});
