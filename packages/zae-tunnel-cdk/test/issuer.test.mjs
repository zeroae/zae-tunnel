// What the issuer construct's CloudFormation template holds (spec #360, decisions 30, 32,
// 35 and 36).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { App, CfnOutput, Duration, Stack, Stage } from "aws-cdk-lib";
import { Template } from "aws-cdk-lib/assertions";
import { Certificate } from "aws-cdk-lib/aws-certificatemanager";
import { ManagedPolicy } from "aws-cdk-lib/aws-iam";
import { unzipSync } from "fflate";
import { Broker, BrokerIssuer, Issuer } from "../dist/index.js";
import {
  MOST_ACCESS_TOKEN_MINUTES,
  MOST_SIGN_IN_MINUTES,
} from "../dist/issuer.js";

const ACCOUNT = { account: "111122223333", region: "us-east-1" };

function issuer({ id = "github", props, env = ACCOUNT } = {}) {
  const stack = new Stack(new App(), "Stack", { env });
  const made = new Issuer(stack, id, props);
  return {
    stack,
    issuer: made,
    // Read once the stack is complete: a stack is synthesised only once.
    get resources() {
      return Template.fromStack(stack).toJSON().Resources ?? {};
    },
  };
}

/** The resources of the type, by their logical ids. */
const all = (resources, type) =>
  Object.entries(resources).filter(([, { Type }]) => Type === type);

function only(resources, type) {
  const found = all(resources, type);
  assert.equal(found.length, 1, `${found.length} of ${type}`);
  return found[0][1].Properties;
}

const count = (resources) =>
  Object.values(resources).reduce((counts, { Type }) => {
    counts[Type] = (counts[Type] ?? 0) + 1;
    return counts;
  }, {});

/** The Lambda's variables. */
const variables = (resources) =>
  only(resources, "AWS::Lambda::Function").Environment.Variables;

// Nothing that runs all month: no network, no bucket, nothing scheduled, no custom
// resource, and no Cognito.
test("with no settings the issuer creates its inventory and nothing else", () => {
  const { resources } = issuer();
  assert.deepEqual(count(resources), {
    "AWS::ApiGatewayV2::Api": 1,
    "AWS::ApiGatewayV2::Stage": 1,
    "AWS::ApiGatewayV2::Integration": 1,
    // Every path, by its methods: GET, POST, and OPTIONS, whose preflight the issuer
    // answers itself.
    "AWS::ApiGatewayV2::Route": 3,
    "AWS::Lambda::Function": 1,
    "AWS::Lambda::Permission": 1,
    "AWS::Logs::LogGroup": 1,
    "AWS::DynamoDB::Table": 1,
    // The token key, and its name.
    "AWS::KMS::Key": 1,
    "AWS::KMS::Alias": 1,
    "AWS::IAM::Role": 1,
    "AWS::IAM::ManagedPolicy": 1,
  });
  const table = only(resources, "AWS::DynamoDB::Table");
  assert.equal(table.BillingMode, "PAY_PER_REQUEST");
  assert.equal(only(resources, "AWS::Lambda::Function").VpcConfig, undefined);
});

// Decision 36: the first deploy, before the App is registered at the issuer's address.
test("with no GitHub App the issuer is told none, and admits nobody", () => {
  const { resources } = issuer();
  const told = variables(resources);
  assert.deepEqual(
    Object.keys(told).filter((name) =>
      name.startsWith("ZAE_TUNNEL_ISSUER_APP"),
    ),
    [],
  );
  assert.equal(told.ZAE_TUNNEL_ISSUER_ADMISSIONS, "[]");
  assert.equal(
    told.ZAE_TUNNEL_ISSUER_CLIENTS,
    '{"documents":[],"registered":[]}',
  );
  assert.equal(told.ZAE_TUNNEL_ISSUER_PAGE_ORIGINS, "[]");
  // Decision 25's defaults.
  assert.equal(told.ZAE_TUNNEL_ISSUER_SIGN_IN_MINUTES, "480");
  assert.equal(told.ZAE_TUNNEL_ISSUER_ACCESS_TOKEN_MINUTES, "5");
});

/** A GitHub App, as the setup script gives it. None of it is a secret. */
const APP = {
  appId: "123456",
  clientId: "Iv23liExampleClient",
  installationId: "7890123",
  keyArn:
    "arn:aws:kms:us-east-1:111122223333:key/1234abcd-12ab-34cd-56ef-1234567890ab",
  clientSecretParameter: "/zae-tunnel/github-app-client-secret",
};

// Decision 30: the private key as a key's ARN, the client secret as a parameter's name.
test("with a GitHub App the issuer is told its ids, its key's ARN and its secret's parameter, and no secret", () => {
  const { resources } = issuer({ props: { gitHubApp: APP } });
  const told = variables(resources);
  assert.deepEqual(
    Object.fromEntries(
      Object.entries(told).filter(([name]) =>
        name.startsWith("ZAE_TUNNEL_ISSUER_APP_"),
      ),
    ),
    {
      ZAE_TUNNEL_ISSUER_APP_ID: APP.appId,
      ZAE_TUNNEL_ISSUER_APP_CLIENT_ID: APP.clientId,
      ZAE_TUNNEL_ISSUER_APP_INSTALLATION: APP.installationId,
      ZAE_TUNNEL_ISSUER_APP_KEY: APP.keyArn,
      ZAE_TUNNEL_ISSUER_APP_SECRET_PARAMETER: APP.clientSecretParameter,
    },
  );
  // CloudFormation makes no SecureString, and the template holds no parameter at all.
  assert.deepEqual(all(resources, "AWS::SSM::Parameter"), []);
});

/**
 * A value with each reference in braces, under the type of the resource it is to, or the
 * pseudo parameter it names.
 */
function text(value, resources) {
  if (typeof value === "string") return value;
  const [[intrinsic, argument]] = Object.entries(value);
  if (intrinsic === "Ref") {
    return `{${resources[argument]?.Type ?? argument}}`;
  }
  if (intrinsic === "Fn::GetAtt") {
    return `{${resources[argument[0]].Type}.${argument[1]}}`;
  }
  assert.equal(intrinsic, "Fn::Join");
  return argument[1].map((part) => text(part, resources)).join(argument[0]);
}

/** Every statement of the role, which is the template's one, and who may assume it. */
function role(resources) {
  // Nothing of another type, such as AWS::IAM::Policy, can attach to the role.
  for (const { Type } of Object.values(resources)) {
    if (Type.startsWith("AWS::IAM::")) {
      assert.ok(
        ["AWS::IAM::Role", "AWS::IAM::ManagedPolicy"].includes(Type),
        Type,
      );
    }
  }
  const made = only(resources, "AWS::IAM::Role");
  assert.equal(made.Policies, undefined);
  const trust = made.AssumeRolePolicyDocument.Statement.map(
    ({ Effect, Action, Principal }) => {
      assert.equal(Effect, "Allow");
      assert.equal(Action, "sts:AssumeRole");
      return Principal;
    },
  );
  const statements = made.ManagedPolicyArns.flatMap(({ Ref }) => {
    const { PolicyDocument, Roles } = resources[Ref].Properties;
    assert.equal(Roles, undefined);
    return PolicyDocument.Statement;
  }).map(({ Effect, Resource, Condition, ...statement }) => {
    assert.equal(Effect, "Allow");
    const resource = Array.isArray(Resource)
      ? Resource.map((each) => text(each, resources))
      : text(Resource, resources);
    const made = { ...statement, Resource: resource };
    if (Condition) {
      made.Condition = Object.fromEntries(
        Object.entries(Condition).map(([operator, keys]) => [
          operator,
          Object.fromEntries(
            Object.entries(keys).map(([key, value]) => [
              key,
              Array.isArray(value)
                ? value.map((v) => text(v, resources))
                : text(value, resources),
            ]),
          ),
        ]),
      );
    }
    return made;
  });
  return { trust, statements };
}

/** What the issuer does with no App: its log, its table and its token key. */
const OWN = [
  {
    Action: ["logs:CreateLogStream", "logs:PutLogEvents"],
    Resource: "{AWS::Logs::LogGroup.Arn}",
  },
  {
    Action: [
      "dynamodb:ConditionCheckItem",
      "dynamodb:DeleteItem",
      "dynamodb:GetItem",
      "dynamodb:PutItem",
      "dynamodb:UpdateItem",
    ],
    Resource: "{AWS::DynamoDB::Table.Arn}",
  },
  // A family's tokens, to revoke them.
  {
    Action: "dynamodb:Query",
    Resource: "{AWS::DynamoDB::Table.Arn}/index/families",
  },
  // It signs with the token key and reads its public half, and cannot read its private.
  {
    Action: ["kms:GetPublicKey", "kms:Sign"],
    Resource: "{AWS::KMS::Key.Arn}",
  },
];

test("the issuer's role is the Lambda's own, and may use its log, its table and its token key and nothing more", () => {
  const { resources } = issuer();
  const { trust, statements } = role(resources);
  assert.deepEqual(trust, [{ Service: "lambda.amazonaws.com" }]);
  assert.deepEqual(statements, OWN);
});

test("with a GitHub App the role may sign with the App's key and do nothing else with it, and read the one parameter", () => {
  const { resources } = issuer({ props: { gitHubApp: APP } });
  assert.deepEqual(role(resources).statements, [
    ...OWN,
    // Signing alone: KMS gives nobody imported material back, and no other action on
    // the key is granted.
    { Action: "kms:Sign", Resource: APP.keyArn },
    {
      Action: "ssm:GetParameter",
      Resource:
        "arn:{AWS::Partition}:ssm:us-east-1:111122223333:parameter/zae-tunnel/github-app-client-secret",
    },
  ]);
});

/**
 * What the issuer's program reads, as its own test has it
 * (`crates/zae-tunnel-issuer/tests/variables.rs`), for the settings of `EVERY`.
 */
const READ = JSON.parse(
  readFileSync(
    join(
      import.meta.dirname,
      "../../../crates/zae-tunnel-issuer/tests/construct/variables.json",
    ),
    "utf8",
  ),
);

/** A setting of each kind, with values the program's test reads back. */
const EVERY = {
  admissions: [
    // A broker with two addresses, whose second team is named by GitHub's id too.
    {
      addresses: ["https://tunnel.example.com", "https://tunnel.example.org"],
      organization: "example",
      teams: ["tunnel-people", "ops"],
      teamIds: { ops: 4711 },
    },
    {
      addresses: ["https://prod.example.com"],
      organization: "example",
      wholeOrganization: true,
    },
  ],
  clientDocuments: [
    "https://zeroae.github.io/zae-tunnel/oauth/cli.json",
    "https://app.example.com/client.json",
  ],
  registeredClients: [
    {
      clientId: "tunnel-page",
      redirectUris: [
        "https://app.example.com/signed-in",
        "http://127.0.0.1/callback",
      ],
    },
  ],
  gitHubApp: APP,
  signInLife: Duration.hours(12),
  accessTokenLife: Duration.minutes(10),
  pageOrigins: ["https://app.example.com"],
};

test("the issuer is told each setting as its program reads it", () => {
  const told = variables(issuer({ props: EVERY }).resources);
  assert.deepEqual(
    Object.fromEntries(Object.keys(READ).map((name) => [name, told[name]])),
    READ,
  );
});

test("a setting the issuer cannot take fails at synthesis, with a message that names it", () => {
  const policy = {
    addresses: ["https://tunnel.example.com"],
    organization: "example",
    teams: ["tunnel-people"],
  };
  const page = { clientId: "page", redirectUris: ["https://app.example.com/"] };
  const cases = [
    [{ admissions: [{ ...policy, addresses: [] }] }, /^Error: admissions /],
    [
      { admissions: [{ ...policy, addresses: ["http://tunnel.example.com"] }] },
      /^Error: admissions /,
    ],
    // A token names the address with no slash after it, as a client writes it.
    [
      {
        admissions: [{ ...policy, addresses: ["https://tunnel.example.com/"] }],
      },
      /^Error: admissions /,
    ],
    [
      { admissions: [policy, policy] },
      /^Error: admissions names .* in two policies/,
    ],
    [
      { admissions: [{ ...policy, organization: "an org" }] },
      /^Error: admissions /,
    ],
    [{ admissions: [{ ...policy, teams: ["a/b"] }] }, /^Error: teams /],
    [{ admissions: [{ ...policy, teams: ["a", "a"] }] }, /^Error: teams /],
    [
      { admissions: [{ ...policy, teamIds: { other: 1 } }] },
      /^Error: teamIds /,
    ],
    [
      { admissions: [{ ...policy, teamIds: { "tunnel-people": 0 } }] },
      /^Error: teamIds /,
    ],
    // Which of the two was meant is not said.
    [
      { admissions: [{ ...policy, wholeOrganization: true }] },
      /^Error: admissions /,
    ],
    [
      { clientDocuments: ["http://app.example.com/cli.json"] },
      /^Error: clientDocuments /,
    ],
    [
      { clientDocuments: ["https://app.example.com"] },
      /^Error: clientDocuments /,
    ],
    [
      { clientDocuments: ["https://app.example.com/c.json#x"] },
      /^Error: clientDocuments /,
    ],
    [
      {
        clientDocuments: [
          "https://app.example.com/c.json",
          "https://app.example.com/c.json",
        ],
      },
      /^Error: clientDocuments /,
    ],
    [
      { registeredClients: [{ ...page, clientId: "" }] },
      /^Error: registeredClients /,
    ],
    [
      { registeredClients: [{ ...page, redirectUris: [] }] },
      /^Error: registeredClients /,
    ],
    // A page off the machine is on https, and the command line on a loopback address.
    [
      {
        registeredClients: [
          { ...page, redirectUris: ["http://localhost/callback"] },
        ],
      },
      /^Error: registeredClients /,
    ],
    [{ registeredClients: [page, page] }, /^Error: registeredClients /],
    [
      {
        clientDocuments: ["https://app.example.com/c.json"],
        registeredClients: [
          { ...page, clientId: "https://app.example.com/c.json" },
        ],
      },
      /^Error: registeredClients /,
    ],
    // Lives are whole minutes: less than one, and one and a half, are refused.
    [{ signInLife: Duration.seconds(30) }, /^Error: signInLife /],
    [{ signInLife: Duration.seconds(90) }, /^Error: signInLife /],
    // One minute past each longest life.
    [
      { accessTokenLife: Duration.minutes(MOST_ACCESS_TOKEN_MINUTES + 1) },
      /^Error: accessTokenLife /,
    ],
    [
      { signInLife: Duration.minutes(MOST_SIGN_IN_MINUTES + 1) },
      /^Error: signInLife /,
    ],
    // A sign-in shorter than the access token it gives.
    [
      { signInLife: Duration.minutes(4), accessTokenLife: Duration.minutes(5) },
      /^Error: signInLife /,
    ],
    [{ pageOrigins: ["https://app.example.com/"] }, /^Error: pageOrigins /],
    [{ gitHubApp: { ...APP, appId: "my-app" } }, /^Error: gitHubApp\.appId /],
    [
      { gitHubApp: { ...APP, installationId: "0" } },
      /^Error: gitHubApp\.installationId /,
    ],
    [
      { gitHubApp: { ...APP, clientId: "a b" } },
      /^Error: gitHubApp\.clientId /,
    ],
    // An alias's grants are none of its key's.
    [
      {
        gitHubApp: {
          ...APP,
          keyArn: "arn:aws:kms:us-east-1:111122223333:alias/github-app",
        },
      },
      /^Error: gitHubApp\.keyArn /,
    ],
    [
      { gitHubApp: { ...APP, clientSecretParameter: "zae-tunnel/secret" } },
      /^Error: gitHubApp\.clientSecretParameter /,
    ],
    [{ roleNameFormat: "PowerUserPB" }, /^Error: roleNameFormat /],
  ];
  for (const [props, message] of cases) {
    assert.throws(() => issuer({ props }), message, JSON.stringify(props));
  }
});

test("a broker admitted later shares no address with one admitted before", () => {
  const { issuer: made } = issuer({
    props: {
      admissions: [
        {
          addresses: ["https://tunnel.example.com"],
          organization: "example",
          teams: ["tunnel-people"],
        },
      ],
    },
  });
  assert.throws(
    () =>
      made.admit({
        addresses: ["https://tunnel.example.com"],
        organization: "example",
        wholeOrganization: true,
      }),
    /^Error: admissions names https:\/\/tunnel\.example\.com in two policies/,
  );
});

// A broker's own address is a token until deploy, and the issuer's program refuses an
// address in two policies at every start (crates/zae-tunnel-issuer/src/variables.rs): a
// broker admitted twice is refused here, before it can stop the issuer.
test("a broker admitted twice is refused at synthesis, though its address is not known until deploy", () => {
  const stack = new Stack(new App(), "Stack", { env: ACCOUNT });
  const github = new Issuer(stack, "github");
  const broker = new Broker(stack, "home", {
    issuer: BrokerIssuer.at(github.url),
  });
  github.admit({
    addresses: broker.addresses,
    organization: "a",
    teams: ["people"],
  });
  assert.throws(
    () =>
      github.admit({
        addresses: broker.addresses,
        organization: "b",
        teams: ["people"],
      }),
    /^Error: admissions names .* in two policies/,
  );
});

test("the formats of names and the boundary are honoured by the issuer's role and policy", () => {
  const { resources } = issuer();
  const named = issuer({
    props: {
      roleNameFormat: "PowerUserPB-{name}",
      policyNameFormat: "PowerUserPB-{name}-policy",
      permissionsBoundary: ManagedPolicy.fromManagedPolicyName(
        new Stack(new App(), "Other"),
        "Boundary",
        "MyBoundary",
      ),
    },
  }).resources;
  const made = only(named, "AWS::IAM::Role");
  assert.equal(made.RoleName, "PowerUserPB-zae-tunnel-github-issuer-us-east-1");
  assert.match(
    JSON.stringify(made.PermissionsBoundary),
    /:policy\/MyBoundary"/,
  );
  assert.equal(
    only(named, "AWS::IAM::ManagedPolicy").ManagedPolicyName,
    "PowerUserPB-zae-tunnel-github-issuer-us-east-1-policy",
  );
  // With none, CloudFormation names them, and there is no boundary.
  const plain = only(resources, "AWS::IAM::Role");
  assert.equal(plain.RoleName, undefined);
  assert.equal(plain.PermissionsBoundary, undefined);
  assert.equal(
    only(resources, "AWS::IAM::ManagedPolicy").ManagedPolicyName,
    undefined,
  );
});

/** How CloudFormation treats each resource of the type when the stack goes. */
const policies = (resources, type) =>
  all(resources, type).map(([, { DeletionPolicy, UpdateReplacePolicy }]) => ({
    DeletionPolicy,
    UpdateReplacePolicy,
  }));

// Unlike the prototype's: as a broker's table and key are (#360, decision 35).
test("by default the table and the token key are kept and protected", () => {
  const { resources } = issuer();
  // Kept but for a create that fails, as the broker's are.
  const kept = {
    DeletionPolicy: "RetainExceptOnCreate",
    UpdateReplacePolicy: "Retain",
  };
  assert.deepEqual(policies(resources, "AWS::DynamoDB::Table"), [kept]);
  assert.deepEqual(policies(resources, "AWS::KMS::Key"), [kept]);
  const table = only(resources, "AWS::DynamoDB::Table");
  assert.equal(table.DeletionProtectionEnabled, true);
  assert.deepEqual(table.PointInTimeRecoverySpecification, {
    PointInTimeRecoveryEnabled: true,
  });
});

test("a disposable issuer leaves nothing behind", () => {
  const { resources } = issuer({ props: { disposable: true } });
  for (const [id, resource] of Object.entries(resources)) {
    for (const policy of ["DeletionPolicy", "UpdateReplacePolicy"]) {
      assert.ok(
        [undefined, "Delete"].includes(resource[policy]),
        `${id}: ${policy} ${resource[policy]}`,
      );
    }
  }
  const table = only(resources, "AWS::DynamoDB::Table");
  assert.equal(table.DeletionProtectionEnabled, false);
  assert.deepEqual(table.PointInTimeRecoverySpecification, {
    PointInTimeRecoveryEnabled: false,
  });
});

/** A value with each reference in braces, under the logical id it is to. */
function rendered(value) {
  if (typeof value === "string") return value;
  if (Array.isArray(value)) return value.map(rendered);
  const [[intrinsic, argument]] = Object.entries(value);
  if (intrinsic === "Ref") return `{${argument}}`;
  if (intrinsic === "Fn::GetAtt") return `{${argument[0]}.${argument[1]}}`;
  assert.equal(intrinsic, "Fn::Join");
  return argument[1].map(rendered).join(argument[0]);
}

/** The JWT authorizer of the broker whose API's logical id begins with `id`. */
const authorizer = (resources, id) =>
  Object.entries(resources).find(
    ([key, { Type }]) =>
      Type === "AWS::ApiGatewayV2::Authorizer" && key.startsWith(id),
  )[1].Properties.JwtConfiguration;

// Decisions 35 and 41: a broker is given the issuer's address and never the construct,
// and the issuer admits each broker by a policy of its own.
test("two brokers name the one issuer by its address, each is admitted there, and a broker with no policy is in none", () => {
  const stack = new Stack(new App(), "Stack", { env: ACCOUNT });
  const github = new Issuer(stack, "github", { gitHubApp: APP });
  const at = BrokerIssuer.at(github.url);
  const certificate = Certificate.fromCertificateArn(
    stack,
    "Certificate",
    "arn:aws:acm:us-east-1:111122223333:certificate/c",
  );
  const dev = new Broker(stack, "dev", {
    issuer: at,
    domains: [{ domainName: "dev.example.com", certificate }],
  });
  const prod = new Broker(stack, "prod", { issuer: at });
  new Broker(stack, "other", { issuer: at });
  github.admit({
    addresses: dev.addresses,
    organization: "example",
    teams: ["dev-people"],
  });
  github.admit({
    addresses: prod.addresses,
    organization: "example",
    teams: ["prod-people"],
  });
  const resources = Template.fromStack(stack).toJSON().Resources;

  const issuers = Object.entries(resources)
    .filter(([, { Type }]) => Type === "AWS::Lambda::Function")
    .map(([, { Properties }]) => Properties.Environment.Variables);
  const told = issuers.find((each) => each.ZAE_TUNNEL_ISSUER_TABLE);
  const url = rendered(told.ZAE_TUNNEL_ISSUER);
  for (const broker of ["dev", "prod", "other"]) {
    assert.equal(rendered(authorizer(resources, broker).Issuer), url, broker);
  }
  const admissions = JSON.parse(rendered(told.ZAE_TUNNEL_ISSUER_ADMISSIONS));
  // Every address of each, as API Gateway checks a token's audience against.
  assert.deepEqual(
    admissions.map(({ addresses }) => addresses),
    [
      rendered(authorizer(resources, "dev").Audience),
      rendered(authorizer(resources, "prod").Audience),
    ],
  );
  assert.equal(admissions[0].addresses[1], "https://dev.example.com");
  assert.deepEqual(
    admissions.map(({ teams }) => teams),
    [[{ name: "dev-people" }], [{ name: "prod-people" }]],
  );
  // The issuer gives a token only for an address a policy names
  // (crates/zae-tunnel-issuer/tests/refusals.rs).
  const named = admissions.flatMap(({ addresses }) => addresses);
  for (const address of rendered(authorizer(resources, "other").Audience)) {
    assert.ok(!named.includes(address), address);
  }
  // The issuer holds nothing of a broker's but its addresses, and no broker anything of
  // GitHub's.
  for (const variables of issuers.filter((each) => each !== told)) {
    assert.deepEqual(
      Object.keys(variables).filter((name) => /ISSUER_|GITHUB|APP_/.test(name)),
      ["ZAE_TUNNEL_ISSUER_AT"],
    );
  }
});

// #418, ADR-0000-001: the first deploy may register the App, in the issuer and its table, with
// the App's empty key and the grants for the two places the credentials go.
const SETUP = { organization: "example" };

test("with gitHubAppSetup and no App, the issuer registers it: the empty App key, its grants and settings, and nothing else new", () => {
  const plain = count(issuer().resources);
  const { resources } = issuer({ props: { gitHubAppSetup: SETUP } });
  assert.deepEqual(count(resources), {
    ...plain,
    // The App's key, with no material until the registration imports it.
    "AWS::KMS::Key": plain["AWS::KMS::Key"] + 1,
  });
  const appKey = all(resources, "AWS::KMS::Key").find(
    ([, { Properties }]) => Properties.Origin === "EXTERNAL",
  );
  assert.ok(appKey, "no key of origin EXTERNAL");
  const [, { Properties, DeletionPolicy, UpdateReplacePolicy }] = appKey;
  assert.equal(Properties.KeySpec, "RSA_2048");
  assert.equal(Properties.KeyUsage, "SIGN_VERIFY");
  // Kept when the next deploy drops it: by then it holds the App's key.
  assert.equal(DeletionPolicy, "RetainExceptOnCreate");
  assert.equal(UpdateReplacePolicy, "Retain");
  const parameter =
    "arn:{AWS::Partition}:ssm:us-east-1:111122223333:parameter/zae-tunnel/github-app-client-secret";
  assert.deepEqual(role(resources).statements, [
    ...OWN,
    {
      Action: [
        "kms:DescribeKey",
        "kms:GetParametersForImport",
        "kms:ImportKeyMaterial",
        "kms:Sign",
      ],
      Resource: "{AWS::KMS::Key.Arn}",
    },
    {
      Action: ["ssm:GetParameter", "ssm:PutParameter"],
      Resource: [parameter, `${parameter}-webhook`],
    },
    // What Systems Manager's guide says the write of a SecureString needs, held to
    // the two parameter names, asked through Systems Manager.
    {
      Action: "kms:Encrypt",
      Resource: "arn:{AWS::Partition}:kms:us-east-1:111122223333:key/*",
      Condition: {
        StringEquals: {
          "kms:EncryptionContext:PARAMETER_ARN": [
            parameter,
            `${parameter}-webhook`,
          ],
          "kms:ViaService": "ssm.us-east-1.{AWS::URLSuffix}",
        },
      },
    },
  ]);
  const told = variables(resources);
  assert.equal(told.ZAE_TUNNEL_ISSUER_SETUP_ORGANIZATION, "example");
  assert.equal(
    told.ZAE_TUNNEL_ISSUER_SETUP_SECRET_PARAMETER,
    "/zae-tunnel/github-app-client-secret",
  );
  assert.equal(
    text(told.ZAE_TUNNEL_ISSUER_SETUP_KEY, resources),
    "{AWS::KMS::Key.Arn}",
  );
  // No route of its own: the setup paths are the issuer's, as every path is.
  assert.deepEqual(
    all(resources, "AWS::ApiGatewayV2::Route").map(
      ([, { Properties }]) => Properties.RouteKey,
    ),
    ["GET /{proxy+}", "POST /{proxy+}", "OPTIONS /{proxy+}"],
  );
});

test("the deploy that gives the issuer its App takes the registration away, grants and all, and keeps what the URL rests on", () => {
  // A CDK app that keeps gitHubAppSetup in its code is left with none of it.
  const configured = issuer({
    props: { gitHubApp: APP, gitHubAppSetup: SETUP },
  }).resources;
  assert.deepEqual(configured, issuer({ props: { gitHubApp: APP } }).resources);
  assert.deepEqual(
    all(configured, "AWS::KMS::Key").map(
      ([, { Properties }]) => Properties.Origin,
    ),
    [undefined],
  );
  assert.deepEqual(
    Object.keys(variables(configured)).filter((name) =>
      name.startsWith("ZAE_TUNNEL_ISSUER_SETUP_"),
    ),
    [],
  );
  assert.doesNotMatch(
    JSON.stringify(role(configured).statements),
    /ImportKeyMaterial|GetParametersForImport|PutParameter|kms:Encrypt/,
  );

  const first = issuer({ props: { gitHubAppSetup: SETUP } }).resources;
  for (const type of [
    "AWS::ApiGatewayV2::Api",
    "AWS::Lambda::Function",
    "AWS::DynamoDB::Table",
  ]) {
    const [[before]] = all(first, type);
    const [[after]] = all(configured, type);
    assert.equal(before, after, type);
  }
});

test("a setting of the registration that it cannot take fails at synthesis", () => {
  for (const [gitHubAppSetup, message] of [
    [{ organization: "an org" }, /^Error: gitHubAppSetup\.organization /],
    [
      { organization: "example", clientSecretParameter: "a//b" },
      /^Error: gitHubAppSetup\.clientSecretParameter /,
    ],
  ]) {
    assert.throws(() => issuer({ props: { gitHubAppSetup } }), message);
  }
});

test("the package ships the issuer's Lambda as a static program for arm64", () => {
  const { resources, stack } = issuer();
  const { Code, Architectures, Runtime, Handler } = only(
    resources,
    "AWS::Lambda::Function",
  );
  assert.deepEqual(Architectures, ["arm64"]);
  assert.equal(Runtime, "provided.al2023");
  assert.equal(Handler, "bootstrap");
  const zip = readFileSync(join(Stage.of(stack).outdir, `asset.${Code.S3Key}`));
  const files = unzipSync(zip);
  assert.deepEqual(Object.keys(files), ["bootstrap"]);
  // The mode the zip's directory gives the file, made on Unix: executable.
  const entry = zip.lastIndexOf("bootstrap") - 46;
  assert.equal(zip.readUInt32LE(entry), 0x02014b50);
  assert.equal((zip.readUInt32LE(entry + 38) >>> 16) & 0o777, 0o755);
  const bootstrap = Buffer.from(files.bootstrap);
  assert.equal(bootstrap.subarray(0, 4).toString("latin1"), "\x7fELF");
  // ELF's e_machine: AArch64.
  assert.equal(bootstrap.readUInt16LE(18), 183);
  // No PT_INTERP: no C library of the system's is loaded.
  const at = Number(bootstrap.readBigUInt64LE(32));
  const size = bootstrap.readUInt16LE(54);
  const headers = Array.from({ length: bootstrap.readUInt16LE(56) }, (_, i) =>
    bootstrap.readUInt32LE(at + i * size),
  );
  assert.ok(headers.includes(1), "no program is loaded");
  assert.ok(!headers.includes(3), "the program loads a system's libraries");
});

// Decision 32: the issuer lets a listed page's origin read its metadata and call its
// token and revocation endpoints, and answers the page's preflight itself
// (crates/zae-tunnel-issuer/src/pages.rs).
test("API Gateway answers no preflight itself, and passes every call to the issuer with no token", () => {
  const { resources } = issuer({
    props: { pageOrigins: ["https://app.example.com"] },
  });
  assert.equal(
    only(resources, "AWS::ApiGatewayV2::Api").CorsConfiguration,
    undefined,
  );
  const routes = all(resources, "AWS::ApiGatewayV2::Route").map(
    ([, { Properties }]) => Properties,
  );
  assert.deepEqual(routes.map(({ RouteKey }) => RouteKey).sort(), [
    "GET /{proxy+}",
    "OPTIONS /{proxy+}",
    "POST /{proxy+}",
  ]);
  for (const { AuthorizationType } of routes) {
    assert.equal(AuthorizationType, "NONE");
  }
});

/**
 * A deployment with the issuer, its App and a broker at it, and the issuer's URL and the
 * App's callback as outputs, as `examples/cdk/github-issuer.ts` comes up in its third
 * deploy.
 */
function withBroker() {
  const stack = new Stack(new App(), "zae-tunnel-home", { env: ACCOUNT });
  const made = new Issuer(stack, "github", {
    clientDocuments: ["https://zeroae.github.io/zae-tunnel/oauth/cli.json"],
    gitHubApp: {
      appId: "123456",
      clientId: "Iv23liExampleClient",
      installationId: "7890123",
      keyArn:
        "arn:aws:kms:us-east-1:111122223333:key/1234abcd-12ab-34cd-56ef-1234567890ab",
      clientSecretParameter: "/zae-tunnel/github-app-client-secret",
    },
  });
  const broker = new Broker(stack, "home", {
    issuer: BrokerIssuer.at(made.url),
  });
  made.admit({
    addresses: broker.addresses,
    organization: "example",
    teams: ["tunnel-people"],
  });
  new CfnOutput(stack, "IssuerUrl", { value: made.url });
  new CfnOutput(stack, "GitHubCallback", { value: made.gitHubCallback });
  return Template.fromStack(stack).toJSON();
}

/**
 * The template of release 0.2, the first that carries the issuer, for `withBroker`. It
 * was synthesised by the construct as ticket #370 left it, before the release was made,
 * with `aws-cdk-lib` 2.278.0, and is the earliest issuer a deployment can have: a later
 * construct is held to it, never it to a later construct.
 */
const ISSUER_0_2 = JSON.parse(
  readFileSync(join(import.meta.dirname, "issuer-0.2.template.json"), "utf8"),
);

/**
 * A value of the template as CloudFormation makes it, for an API whose id AWS gave as
 * `a1b2c3d4e5`: its `ApiEndpoint` is AWS's own hostname for it, by its id, as
 * https://docs.aws.amazon.com/AWSCloudFormation/latest/TemplateReference/aws-resource-apigatewayv2-api.html
 * says.
 */
function resolved(value, api) {
  if (typeof value === "string") return value;
  const [of, attribute] = value["Fn::GetAtt"] ?? [];
  if (of === api && attribute === "ApiEndpoint") {
    return "https://a1b2c3d4e5.execute-api.us-east-1.amazonaws.com";
  }
  if (value["Fn::Join"]) {
    const [separator, parts] = value["Fn::Join"];
    return parts.map((part) => resolved(part, api)).join(separator);
  }
  throw new Error(`no value for ${JSON.stringify(value)}`);
}

/** The issuer's URL where each part of the deployment reads it, made. */
function whereTheUrlIs(template) {
  const [[api]] = all(template.Resources, "AWS::ApiGatewayV2::Api").filter(
    ([, { Properties }]) => Properties.Name.endsWith("-issuer"),
  );
  const lambdas = all(template.Resources, "AWS::Lambda::Function").map(
    ([, { Properties }]) => Properties.Environment.Variables,
  );
  const make = (value) => resolved(value, api);
  const [authorizer] = all(template.Resources, "AWS::ApiGatewayV2::Authorizer");
  return {
    api,
    signed: make(
      lambdas.find((it) => it.ZAE_TUNNEL_ISSUER_TABLE).ZAE_TUNNEL_ISSUER,
    ),
    broker: make(
      lambdas.find((it) => it.ZAE_TUNNEL_ISSUER_AT).ZAE_TUNNEL_ISSUER_AT,
    ),
    authorizer: make(authorizer[1].Properties.JwtConfiguration.Issuer),
    output: make(template.Outputs.IssuerUrl.Value),
    callback: make(template.Outputs.GitHubCallback.Value),
  };
}

// Ticket #370, spec #360 decision 35: across an upgrade of the construct, the API that
// owns the issuer's URL is kept, so the URL is the same everywhere it is read: the `iss`
// the issuer signs, the broker's issuer, which names each owner from it and a subject
// (crates/zae-tunnel-broker/tests/owners.rs holds the owner for this URL), its
// authorizer's, and the App's callback.
test("an issuer of release 0.2 upgrades with its API as it was, so its URL, its App's callback and each broker's issuer are the same", () => {
  const before = whereTheUrlIs(ISSUER_0_2);
  const after = whereTheUrlIs(withBroker());

  const url = "https://a1b2c3d4e5.execute-api.us-east-1.amazonaws.com";
  assert.deepEqual(before, {
    api: before.api,
    signed: url,
    broker: url,
    authorizer: url,
    output: url,
    callback: `${url}/github/callback`,
  });
  assert.deepEqual(after, before);
  // The API itself as it was: a change to it is one to look at, and the update procedure
  // stops one that CloudFormation makes by replacing it (bin/update.mjs).
  const api = withBroker().Resources[before.api];
  const { DeletionPolicy, UpdateReplacePolicy, Properties, Metadata } =
    ISSUER_0_2.Resources[before.api];
  assert.deepEqual(
    {
      Type: api.Type,
      Properties: api.Properties,
      DeletionPolicy: api.DeletionPolicy,
      UpdateReplacePolicy: api.UpdateReplacePolicy,
      durable: api.Metadata?.["zae-tunnel:durable"],
    },
    {
      Type: "AWS::ApiGatewayV2::Api",
      Properties,
      DeletionPolicy,
      UpdateReplacePolicy,
      durable: Metadata["zae-tunnel:durable"],
    },
  );
});

test("the configured issuer verifies pings with a separate parameter and cannot write either secret", () => {
  const webhookSecretParameter = "/zae-tunnel/ping";
  const gitHubApp = { ...APP, webhookSecretParameter };
  const { resources } = issuer({ props: { gitHubApp } });
  assert.equal(
    variables(resources).ZAE_TUNNEL_ISSUER_WEBHOOK_PARAMETER,
    webhookSecretParameter,
  );
  const prefix = "arn:{AWS::Partition}:ssm:us-east-1:111122223333:parameter";
  assert.deepEqual(role(resources).statements, [
    ...OWN,
    { Action: "kms:Sign", Resource: APP.keyArn },
    {
      Action: "ssm:GetParameter",
      Resource: [
        prefix + APP.clientSecretParameter,
        prefix + webhookSecretParameter,
      ],
    },
  ]);
  for (const bad of [APP.clientSecretParameter, "relative/path", "*", ""]) {
    assert.throws(
      () =>
        issuer({
          props: { gitHubApp: { ...APP, webhookSecretParameter: bad } },
        }),
      /webhookSecretParameter/,
    );
  }
});
