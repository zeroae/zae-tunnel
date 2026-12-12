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

// #361: release 0.1.0's top-level name for the own pool's redirects is deprecated.
test("page-origins.ts gives the page's redirect to the construct's own pool, by BrokerIssuer.ownPool", () => {
  const source = readFileSync(join(folder, "page-origins.ts"), "utf8");
  assert.match(
    source,
    /\bissuer: BrokerIssuer\.ownPool\(\{\s*pageRedirects: \[/,
  );
  assert.equal(source.match(/\bpageRedirects:/g)?.length, 1);
});

// #363: a broker at an issuer outside the deployment holds nothing of any provider.
test("outside-issuer.ts deploys a broker that takes the issuer's tokens, and no Cognito", (t) => {
  const template = synthesise(t, "outside-issuer.ts");
  const types = Object.values(template.Resources).map(({ Type }) => Type);

  assert.deepEqual(
    types.filter((type) => type.startsWith("AWS::Cognito::")),
    [],
  );
  const authorizer = only(template, "AWS::ApiGatewayV2::Authorizer");
  assert.equal(
    authorizer.JwtConfiguration.Issuer,
    "https://issuer.example.com",
  );
  const variables = only(template, "AWS::Lambda::Function").Environment
    .Variables;
  assert.equal(variables.ZAE_TUNNEL_ISSUER_AT, "https://issuer.example.com");
  assert.equal(variables.ZAE_TUNNEL_SCOPE, "tunnels");
  assert.equal(variables.ZAE_TUNNEL_OTHER_SCOPES, "offline_access");
  assert.ok(
    template.Outputs?.BrokerUrl,
    "outside-issuer.ts gives no BrokerUrl",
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
