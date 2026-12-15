// Each app of the example synthesises with no AWS. It is run as the CDK CLI runs it,
// the program with CDK_OUTDIR set, where the app writes its templates; not through the
// CLI itself, which gathers the account from AWS's credentials to give the app
// CDK_DEFAULT_ACCOUNT, as https://docs.aws.amazon.com/cdk/v2/guide/environments.html
// says. Measured with the pinned CLI, 2.1149.0, on 2026-12-07: run by
// `cdk synth --debug`, a program saw CDK_OUTDIR set, and with no credentials the CLI
// logged "Unable to determine the default AWS account (CredentialsProviderError)".
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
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
function synthesise(t, app, stack = "zae-tunnel-home", context = {}) {
  const out = mkdtempSync(join(tmpdir(), "zae-tunnel-cdk-example-"));
  t.after(() => rmSync(out, { recursive: true, force: true }));
  const env = Object.fromEntries(
    Object.entries(process.env).filter(
      ([name]) => !name.startsWith("AWS_") && !name.startsWith("CDK_"),
    ),
  );
  execFileSync(process.execPath, [app], {
    cwd: folder,
    // How the CLI gives the app its context, `-c` among it.
    env: { ...env, CDK_OUTDIR: out, CDK_CONTEXT_JSON: JSON.stringify(context) },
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

// #380: a deployment chooses its issuer apart from every other. This one runs none: its
// broker is given an independent issuer's URL and the client registered there for
// zae-tunnel's clients, and holds nothing of GitHub or of Cognito.
test("independent-issuer.ts deploys a broker at an issuer it does not run, with the client registered there, and no Cognito, no issuer and no team", (t) => {
  for (const [context, issuer] of [
    [{}, "https://login.example.com/realms/acme"],
    [
      { issuer: "https://127.0.0.1:8443/realms/acme" },
      "https://127.0.0.1:8443/realms/acme",
    ],
  ]) {
    const template = synthesise(
      t,
      "independent-issuer.ts",
      "zae-tunnel-home",
      context,
    );
    const types = Object.values(template.Resources).map(({ Type }) => Type);

    assert.deepEqual(
      types.filter((type) => type.startsWith("AWS::Cognito::")),
      [],
    );
    // The broker's Lambda alone: no issuer runs in the deployment.
    const variables = only(template, "AWS::Lambda::Function").Environment
      .Variables;
    assert.equal(variables.ZAE_TUNNEL_ISSUER_AT, issuer);
    assert.equal(variables.ZAE_TUNNEL_CLIENT_ID, "zae-tunnel");
    assert.equal(variables.ZAE_TUNNEL_SCOPE, "tunnels");
    assert.deepEqual(
      Object.keys(variables).filter((name) =>
        /GITHUB|TEAM|ORGANI[SZ]ATION|ADMISSION|_APP_/.test(name),
      ),
      [],
    );
    assert.equal(
      only(template, "AWS::ApiGatewayV2::Authorizer").JwtConfiguration.Issuer,
      issuer,
    );
    assert.ok(template.Outputs?.BrokerUrl, "no BrokerUrl");
  }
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

/** The GitHub App's context, as the second deploy of github-issuer.ts gives it. */
const APP = {
  appId: "123456",
  appClientId: "Iv23liExampleClient",
  installationId: "7890123",
  appKeyArn:
    "arn:aws:kms:us-east-1:111122223333:key/1234abcd-12ab-34cd-56ef-1234567890ab",
  clientSecretParameter: "/zae-tunnel/github-app-client-secret",
};
const BROKER = { organization: "example", team: "tunnel-people" };

/** The template's resources, by logical id, as id and type. */
const inventory = (template) =>
  Object.entries(template.Resources).map(([id, { Type }]) => `${id} ${Type}`);

/** The variables of the Lambda that has the issuer's. */
const issuerVariables = (template) =>
  all(template, "AWS::Lambda::Function")
    .map(({ Environment }) => Environment.Variables)
    .find((variables) => variables.ZAE_TUNNEL_ISSUER_TABLE);

// #369, decision 36: the issuer first, then its App, then the broker, and no Cognito.
test("github-issuer.ts comes up in three deploys, the issuer first, then its App, then the broker it admits", (t) => {
  const first = synthesise(t, "github-issuer.ts");
  const second = synthesise(t, "github-issuer.ts", "zae-tunnel-home", APP);
  const third = synthesise(t, "github-issuer.ts", "zae-tunnel-home", {
    ...APP,
    ...BROKER,
  });
  for (const template of [first, second, third]) {
    const types = Object.values(template.Resources).map(({ Type }) => Type);
    assert.deepEqual(
      types.filter((type) => type.startsWith("AWS::Cognito::")),
      [],
    );
  }

  // The issuer alone, which serves its metadata and keys and signs nobody in.
  assert.equal(all(first, "AWS::ApiGatewayV2::Authorizer").length, 0);
  assert.equal(all(first, "AWS::Lambda::Function").length, 1);
  assert.deepEqual(
    Object.keys(issuerVariables(first)).filter((name) =>
      name.includes("_APP_"),
    ),
    [],
  );
  assert.ok(first.Outputs?.IssuerUrl, "no IssuerUrl");
  assert.ok(first.Outputs?.GitHubCallback, "no GitHubCallback");

  // Its App, and still no broker.
  assert.equal(all(second, "AWS::ApiGatewayV2::Authorizer").length, 0);
  assert.equal(
    issuerVariables(second).ZAE_TUNNEL_ISSUER_APP_KEY,
    APP.appKeyArn,
  );

  // The broker, at the issuer's address, admitted there by the team.
  const { JwtConfiguration } = only(third, "AWS::ApiGatewayV2::Authorizer");
  const told = issuerVariables(third);
  assert.deepEqual(JwtConfiguration.Issuer, told.ZAE_TUNNEL_ISSUER);
  assert.match(
    JSON.stringify(told.ZAE_TUNNEL_ISSUER_ADMISSIONS),
    /\\"organization\\":\\"example\\",\\"teams\\":\[\{\\"name\\":\\"tunnel-people\\"\}\]/,
  );
  assert.ok(third.Outputs?.BrokerUrl, "no BrokerUrl");

  // Each deploy keeps what the one before made, under the same ids, and adds nothing for
  // the order: nothing that waits, no custom resource, nothing that bills while it does.
  assert.deepEqual(
    inventory(first).filter((each) => !inventory(second).includes(each)),
    [],
  );
  assert.deepEqual(inventory(second), inventory(first));
  const added = inventory(third).filter(
    (each) => !inventory(second).includes(each),
  );
  assert.deepEqual(
    added.filter((each) => !each.startsWith("home")),
    [],
  );
  for (const template of [first, second, third]) {
    for (const each of inventory(template)) {
      assert.doesNotMatch(each, / (Custom::|AWS::CloudFormation::)/);
    }
  }
});

// #418, ADR-0000-001: the first deploy may register a new App, and the second, with the App,
// takes the registration away.
test("github-issuer.ts registers a new App in the first deploy alone, and the second drops its grants and keeps its key and URL", (t) => {
  const first = synthesise(t, "github-issuer.ts", "zae-tunnel-home", {
    setupOrganization: "example",
  });
  const second = synthesise(t, "github-issuer.ts", "zae-tunnel-home", {
    ...APP,
    // Left in the context, and ignored: the App is given.
    setupOrganization: "example",
  });
  assert.equal(
    issuerVariables(first).ZAE_TUNNEL_ISSUER_SETUP_ORGANIZATION,
    "example",
  );
  assert.deepEqual(
    Object.keys(issuerVariables(second)).filter((name) =>
      name.includes("_SETUP_"),
    ),
    [],
  );
  // Only the App's key leaves the stack, and it is kept.
  const dropped = inventory(first).filter(
    (each) => !inventory(second).includes(each),
  );
  assert.equal(dropped.length, 1, dropped.join(", "));
  const [id, type] = dropped[0].split(" ");
  assert.equal(type, "AWS::KMS::Key");
  assert.equal(first.Resources[id].UpdateReplacePolicy, "Retain");
  assert.equal(first.Resources[id].DeletionPolicy, "RetainExceptOnCreate");
  assert.doesNotMatch(
    JSON.stringify(second),
    /ImportKeyMaterial|PutParameter|SETUP_/,
  );
});

test("github-issuer.ts makes no broker before the App, which is the order's second step", () => {
  const out = mkdtempSync(join(tmpdir(), "zae-tunnel-cdk-example-"));
  try {
    const refused = spawnSync(process.execPath, ["github-issuer.ts"], {
      cwd: folder,
      env: {
        PATH: process.env.PATH,
        CDK_OUTDIR: out,
        CDK_CONTEXT_JSON: JSON.stringify(BROKER),
      },
      encoding: "utf8",
    });
    assert.notEqual(refused.status, 0);
    assert.match(refused.stderr, /the GitHub App comes before the broker/);
  } finally {
    rmSync(out, { recursive: true, force: true });
  }
});
