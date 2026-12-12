// What our own deployments' templates hold.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { Broker } from "@zeroae/zae-tunnel-cdk";
import { App, Stack } from "aws-cdk-lib";
import { Template } from "aws-cdk-lib/assertions";
import {
  ORIGIN as BROWSER_EXAMPLE_ORIGIN,
  REDIRECT as BROWSER_EXAMPLE_REDIRECT,
} from "../../examples/browser/address.mjs";
import { deployments } from "../deployments.ts";

// Built once, on the first call of `template`, not at import, so that an app which
// cannot be built fails each test under its own name, with the error of that one build.
let built;
function template(name) {
  built ??= (() => {
    try {
      const app = new App();
      deployments(app);
      return { app };
    } catch (error) {
      return { error };
    }
  })();
  if (built.error) throw built.error;
  const stack = built.app.node.tryFindChild(name);
  assert.ok(stack, `there is no stack ${name}`);
  assert.equal(stack.region, "us-east-1");
  return Template.fromStack(stack).toJSON();
}

const only = (resources, type) => {
  const found = Object.values(resources).filter(({ Type }) => Type === type);
  assert.equal(found.length, 1, `${found.length} of ${type}`);
  return found[0];
};

const ids = ["test", "real"];

/** The roles of a deployment's stack, which a managed policy each is for. */
const roles = {
  test: [
    "node",
    "broker",
    "session-check",
    "examples",
    "pairings-node",
    "pairings",
  ],
  real: ["node", "broker"],
};

for (const id of ids) {
  test(`the ${id} deployment's roles and policies are named as the account requires, with its boundary`, () => {
    const resources = Object.values(template(`zae-tunnel-${id}`).Resources);
    const properties = (type) =>
      resources
        .filter(({ Type }) => Type === type)
        .map(({ Properties }) => Properties);

    assert.deepEqual(
      properties("AWS::IAM::Role").map(({ RoleName, PermissionsBoundary }) => [
        RoleName,
        JSON.stringify(PermissionsBoundary),
      ]),
      roles[id].map((role) => [
        `PowerUserPB-zae-tunnel-${id}-${role}-us-east-1`,
        '{"Fn::Join":["",["arn:",{"Ref":"AWS::Partition"},":iam::",{"Ref":"AWS::AccountId"},":policy/ZAEPowerUserBoundary"]]}',
      ]),
    );
    assert.deepEqual(
      properties("AWS::IAM::ManagedPolicy").map(
        ({ ManagedPolicyName }) => ManagedPolicyName,
      ),
      roles[id].map(
        (policy) => `PowerUserPB-zae-tunnel-${id}-${policy}-us-east-1`,
      ),
    );
    for (const { Type } of resources) {
      assert.ok(
        !Type.startsWith("AWS::IAM::") ||
          ["AWS::IAM::Role", "AWS::IAM::ManagedPolicy"].includes(Type),
        Type,
      );
    }
  });
}

test("deploying prints the test deployment's broker URL", () => {
  const { Outputs } = template("zae-tunnel-test");

  assert.equal(Outputs.BrokerUrl.Value["Fn::GetAtt"]?.[1], "ApiEndpoint");
});

test("the test deployment may be destroyed and the real one is kept", () => {
  const of = (name) => {
    const { Resources } = template(name);
    const table = only(Resources, "AWS::DynamoDB::Table");
    const pool = only(Resources, "AWS::Cognito::UserPool");
    return [
      table.Properties.DeletionProtectionEnabled,
      pool.Properties.DeletionProtection,
      ...[table, pool, only(Resources, "AWS::KMS::Key")].map(
        ({ DeletionPolicy }) => DeletionPolicy,
      ),
    ];
  };

  assert.deepEqual(of("zae-tunnel-test"), [
    false,
    "INACTIVE",
    ...Array(3).fill("Delete"),
  ]);
  assert.deepEqual(of("zae-tunnel-real"), [
    true,
    "ACTIVE",
    ...Array(3).fill("RetainExceptOnCreate"),
  ]);
});

test("the real deployment's broker answers at tunnel.dev.zeroae.com", () => {
  const { Outputs, Parameters, Resources } = template("zae-tunnel-real");
  const of = (type) => only(Resources, type).Properties;

  assert.equal(Outputs.BrokerUrl.Value, "https://tunnel.dev.zeroae.com");
  // The zone's id is given on the first deploy. It is not in the repository, and
  // nothing is looked up.
  assert.equal(Parameters.HostedZoneId.Type, "AWS::Route53::HostedZone::Id");
  assert.equal(Parameters.HostedZoneId.Default, undefined);

  const { DomainName, DomainNameConfigurations } = of(
    "AWS::ApiGatewayV2::DomainName",
  );
  assert.equal(DomainName, "tunnel.dev.zeroae.com");
  const certificate = Resources[DomainNameConfigurations[0].CertificateArn.Ref];
  assert.equal(certificate.Type, "AWS::CertificateManager::Certificate");
  assert.equal(certificate.Properties.DomainName, "tunnel.dev.zeroae.com");
  assert.equal(certificate.Properties.ValidationMethod, "DNS");
  assert.deepEqual(certificate.Properties.DomainValidationOptions, [
    {
      DomainName: "tunnel.dev.zeroae.com",
      HostedZoneId: { Ref: "HostedZoneId" },
    },
  ]);

  const record = of("AWS::Route53::RecordSet");
  assert.equal(record.Name, "tunnel.dev.zeroae.com.");
  assert.equal(record.Type, "A");
  assert.deepEqual(record.HostedZoneId, { Ref: "HostedZoneId" });
  const [domain] = Object.keys(Resources).filter(
    (id) => Resources[id].Type === "AWS::ApiGatewayV2::DomainName",
  );
  assert.deepEqual(record.AliasTarget, {
    DNSName: { "Fn::GetAtt": [domain, "RegionalDomainName"] },
    HostedZoneId: { "Fn::GetAtt": [domain, "RegionalHostedZoneId"] },
  });
});

test("a certificate that is not issued leaves nothing protected behind", () => {
  const { Resources } = template("zae-tunnel-real");
  const [certificate] = Object.keys(Resources).filter(
    (id) => Resources[id].Type === "AWS::CertificateManager::Certificate",
  );

  for (const type of ["AWS::DynamoDB::Table", "AWS::Cognito::UserPool"]) {
    assert.ok(only(Resources, type).DependsOn?.includes(certificate), type);
  }
});

test("a grant lives two minutes in the test deployment and an hour in the real one", () => {
  const minutes = ids.map((id) => {
    const { Resources } = template(`zae-tunnel-${id}`);
    const { Environment } = only(Resources, "AWS::Lambda::Function").Properties;
    return Environment.Variables.ZAE_TUNNEL_GRANT_MINUTES;
  });

  assert.deepEqual(minutes, ["2", "60"]);
});

test("sign-in stays on Cognito's own address", () => {
  for (const name of ["zae-tunnel-test", "zae-tunnel-real"]) {
    const { Resources } = template(name);
    const domain = only(Resources, "AWS::Cognito::UserPoolDomain").Properties;
    assert.equal(domain.CustomDomainConfig, undefined);
  }
});

test("our deployments set the own pool's settings in BrokerIssuer.ownPool, not by their deprecated top-level names", () => {
  const source = readFileSync(
    new URL("../deployments.ts", import.meta.url),
    "utf8",
  );
  // What is left once each call of BrokerIssuer.ownPool is taken out.
  const outside = source.replace(/BrokerIssuer\.ownPool\(\{[\s\S]*?\}\)/g, "");
  for (const name of ["signInLife", "pageRedirects"]) {
    assert.doesNotMatch(
      outside,
      new RegExp(`\\b${name}\\s*:`),
      `infra/deployments.ts sets ${name} at the top level`,
    );
  }
});

test("the two deployments share no name and no tag", () => {
  const [test, real] = ids.map((id) => {
    const { Resources } = template(`zae-tunnel-${id}`);
    const { Tags } = only(Resources, "AWS::DynamoDB::Table").Properties;
    assert.deepEqual(Tags, [{ Key: "zae-tunnel-deployment", Value: id }]);
    return Object.values(Resources).flatMap(({ Type, Properties }) => [
      ...Object.entries(Properties)
        .filter(([key]) => /^(.*Name|Identifier)$/.test(key))
        .filter(
          ([key, name]) => key !== "StageName" && typeof name === "string",
        )
        .map(([, name]) => `${Type} ${name}`),
      ...[Properties.Tags ?? Properties.UserPoolTags ?? []]
        .flat()
        .map((tags) => `tag ${JSON.stringify(tags)}`),
    ]);
  });

  assert.ok(test.length > 20, test.join("\n"));
  assert.deepEqual(
    test.filter((mark) => real.includes(mark)),
    [],
  );
});

test("each broker's role may start sessions only to its own deployment's tunnels, with its own document", () => {
  for (const id of ids) {
    const { Resources } = template(`zae-tunnel-${id}`);
    const start = Object.values(Resources)
      .filter(({ Type }) => Type === "AWS::IAM::ManagedPolicy")
      .filter(({ Properties }) =>
        Properties.ManagedPolicyName.includes("-broker-"),
      )
      .flatMap(({ Properties }) => Properties.PolicyDocument.Statement)
      .filter(({ Action }) =>
        [Action]
          .flat()
          .some((action) => /^(ssm:(Start.*|\*)|\*)$/.test(action)),
      );

    const [document] = Object.keys(Resources).filter(
      (key) => Resources[key].Type === "AWS::SSM::Document",
    );
    assert.equal(Resources[document].Properties.Name, `zae-tunnel-${id}-port`);
    const arn = (...resource) => ({
      "Fn::Join": [
        "",
        [
          "arn:",
          { Ref: "AWS::Partition" },
          ":ssm:us-east-1:",
          { Ref: "AWS::AccountId" },
          ...resource,
        ],
      ],
    });
    assert.deepEqual(
      start.map(({ Resource, Condition }) => [Resource, Condition]),
      [
        [
          arn(":managed-instance/*"),
          {
            StringEquals: { "ssm:resourceTag/zae-tunnel-deployment": id },
            BoolIfExists: { "ssm:SessionDocumentAccessCheck": "true" },
          },
        ],
        [arn(":document/", { Ref: document }), undefined],
      ],
    );
  }
});

test("a page on this machine may sign in to the test deployment and call its broker, and to the real one no page", () => {
  const of = (name) => {
    const { Resources } = template(name);
    return [
      only(Resources, "AWS::Cognito::UserPoolClient").Properties.CallbackURLs,
      only(Resources, "AWS::ApiGatewayV2::Api").Properties.CorsConfiguration
        ?.AllowOrigins,
    ];
  };

  assert.deepEqual(of("zae-tunnel-test"), [
    ["http://127.0.0.1/callback", "http://localhost:8080/"],
    ["http://localhost:8080"],
  ]);
  assert.deepEqual(of("zae-tunnel-real"), [
    ["http://127.0.0.1/callback"],
    undefined,
  ]);
});

test("the test deployment lists the browser example's redirect address and origin", () => {
  const { Resources } = template("zae-tunnel-test");
  const client = only(Resources, "AWS::Cognito::UserPoolClient");
  const api = only(Resources, "AWS::ApiGatewayV2::Api");

  assert.ok(client.Properties.CallbackURLs.includes(BROWSER_EXAMPLE_REDIRECT));
  assert.ok(
    api.Properties.CorsConfiguration.AllowOrigins.includes(
      BROWSER_EXAMPLE_ORIGIN,
    ),
  );
});

test("a role of the test deployment's alone may start the sessions that its broker may, and nothing else", () => {
  const { Outputs, Resources } = template("zae-tunnel-test");
  const named = (type, key, name) => {
    const found = Object.entries(Resources).filter(
      ([, { Type, Properties }]) =>
        Type === type && Properties[key].includes(`-${name}-`),
    );
    assert.equal(found.length, 1, name);
    return found[0];
  };
  const statements = (role) => {
    const [, policy] = named(
      "AWS::IAM::ManagedPolicy",
      "ManagedPolicyName",
      role,
    );
    return policy.Properties.PolicyDocument.Statement;
  };

  const check = statements("session-check");
  assert.equal(check.length, 2);
  assert.deepEqual(
    check,
    statements("broker").filter(({ Action }) => Action === "ssm:StartSession"),
  );

  const [id, role] = named("AWS::IAM::Role", "RoleName", "session-check");
  const [policy] = named(
    "AWS::IAM::ManagedPolicy",
    "ManagedPolicyName",
    "session-check",
  );
  assert.deepEqual(role.Properties.ManagedPolicyArns, [{ Ref: policy }]);
  assert.equal(role.Properties.Policies, undefined);
  // Whoever of the account may assume roles, and nobody elsewhere.
  const trust = role.Properties.AssumeRolePolicyDocument.Statement;
  assert.equal(trust.length, 1);
  assert.equal(trust[0].Action, "sts:AssumeRole");
  assert.deepEqual(Object.keys(trust[0].Principal), ["AWS"]);
  assert.match(
    JSON.stringify(trust[0].Principal.AWS),
    /"Ref":"AWS::AccountId"\},":root"/,
  );
  assert.deepEqual(Outputs.SessionCheckRoleArn.Value, {
    "Fn::GetAtt": [id, "Arn"],
  });
});

test("the runs of the examples sign in as users of the test deployment's alone, one for each system, whom nobody is sent a message for", () => {
  const users = (name) =>
    Object.values(template(name).Resources).filter(
      ({ Type }) => Type === "AWS::Cognito::UserPoolUser",
    );
  const { Resources, Outputs } = template("zae-tunnel-test");
  const [pool] = Object.keys(Resources).filter(
    (id) => Resources[id].Type === "AWS::Cognito::UserPool",
  );

  assert.equal(users("zae-tunnel-real").length, 0);
  // So that runs on Linux, Windows and macOS go at once (scripts/examples/parts.mjs,
  // `examplesUser`, which reads these outputs).
  const examples = users("zae-tunnel-test").filter(({ Properties }) =>
    Properties.Username.startsWith("examples"),
  );
  const systems = { Linux: "linux", Windows: "windows", Macos: "macos" };
  assert.equal(examples.length, Object.keys(systems).length);
  for (const [output, system] of Object.entries(systems)) {
    const username = `examples-${system}@example.invalid`;
    const user = examples.find(
      ({ Properties }) => Properties.Username === username,
    );
    assert.deepEqual(
      user?.Properties,
      {
        UserPoolId: { Ref: pool },
        Username: username,
        UserAttributes: [
          { Name: "email", Value: username },
          { Name: "email_verified", Value: "true" },
        ],
        MessageAction: "SUPPRESS",
      },
      username,
    );
    assert.equal(Outputs[`ExamplesUser${output}`].Value, username);
  }
  // The one user that every system's run shared is gone.
  assert.equal(Outputs.ExamplesUser, undefined);
  assert.deepEqual(Outputs.ExamplesUserPoolId.Value, { Ref: pool });
});

test("the run's role is GitHub Actions' on main and on a release's tag alone, and may set its test users' passwords, read what it checks, and start a session as its broker may and end one its broker started", () => {
  const { Resources, Outputs } = template("zae-tunnel-test");
  const named = (type, name) =>
    Object.entries(Resources).find(
      ([, { Type, Properties }]) =>
        Type === type &&
        (Properties.RoleName ?? Properties.ManagedPolicyName) === name,
    );
  const name = "PowerUserPB-zae-tunnel-test-examples-us-east-1";
  const [, role] = named("AWS::IAM::Role", name);
  const [, check] = named(
    "AWS::IAM::ManagedPolicy",
    "PowerUserPB-zae-tunnel-test-session-check-us-east-1",
  );
  const sessionStarts = check.Properties.PolicyDocument.Statement;
  const [brokerRole] = Object.entries(Resources).find(
    ([, { Type, Properties }]) =>
      Type === "AWS::IAM::Role" &&
      Properties.RoleName === "PowerUserPB-zae-tunnel-test-broker-us-east-1",
  );
  assert.equal(sessionStarts.length, 2);
  const [policyId, policy] = named("AWS::IAM::ManagedPolicy", name);
  const [pool] = Object.keys(Resources).filter(
    (id) => Resources[id].Type === "AWS::Cognito::UserPool",
  );
  const issuer = "token.actions.githubusercontent.com";

  assert.deepEqual(role.Properties.AssumeRolePolicyDocument.Statement, [
    {
      Action: "sts:AssumeRoleWithWebIdentity",
      Effect: "Allow",
      Principal: {
        Federated: {
          "Fn::Join": [
            "",
            [
              "arn:",
              { Ref: "AWS::Partition" },
              ":iam::",
              { Ref: "AWS::AccountId" },
              `:oidc-provider/${issuer}`,
            ],
          ],
        },
      },
      // A run of the examples' workflow on main. Not another tag, nor a pull request,
      // nor a job with an environment, nor another workflow.
      Condition: {
        StringEquals: {
          [`${issuer}:aud`]: "sts.amazonaws.com",
          [`${issuer}:sub`]:
            "repo:zeroae@11018406/zae-tunnel@1480117930:ref:refs/heads/main",
          [`${issuer}:job_workflow_ref`]:
            "zeroae/zae-tunnel/.github/workflows/examples.yml@refs/heads/main",
        },
      },
    },
    {
      Action: "sts:AssumeRoleWithWebIdentity",
      Effect: "Allow",
      Principal: {
        Federated: {
          "Fn::Join": [
            "",
            [
              "arn:",
              { Ref: "AWS::Partition" },
              ":iam::",
              { Ref: "AWS::AccountId" },
              `:oidc-provider/${issuer}`,
            ],
          ],
        },
      },
      // And the run that a release calls on its tag, before it publishes (#91): the
      // examples' workflow at that same tag.
      Condition: {
        StringEquals: { [`${issuer}:aud`]: "sts.amazonaws.com" },
        StringLike: {
          [`${issuer}:sub`]:
            "repo:zeroae@11018406/zae-tunnel@1480117930:ref:refs/tags/v*",
          [`${issuer}:job_workflow_ref`]:
            "zeroae/zae-tunnel/.github/workflows/examples.yml@refs/tags/v*",
        },
      },
    },
  ]);
  assert.deepEqual(role.Properties.ManagedPolicyArns, [{ Ref: policyId }]);
  // A session as long as the longest run's job, 266 minutes: a release's full list, which
  // gives way to another run first (scripts/repository.test.mjs holds the workflow to it).
  assert.equal(role.Properties.MaxSessionDuration, 266 * 60);
  assert.deepEqual(policy.Properties.PolicyDocument.Statement, [
    {
      Action: "cognito-idp:AdminSetUserPassword",
      Effect: "Allow",
      Resource: { "Fn::GetAtt": [pool, "Arn"] },
    },
    {
      Action: "cloudformation:DescribeStacks",
      Effect: "Allow",
      Resource: { Ref: "AWS::StackId" },
    },
    // Neither takes a resource of its own.
    {
      Action: ["ssm:DescribeInstanceInformation", "ssm:DescribeSessions"],
      Effect: "Allow",
      Resource: "*",
    },
    // The stranger's session: to the test deployment's tunnels alone, with its document
    // alone, as its broker may start one.
    ...sessionStarts,
    // A lost session: one that the test broker's role started, and no other. AWS tags
    // each session with the `aws:userid` of whoever started it: the role's id, then
    // the name of its session.
    {
      Action: "ssm:TerminateSession",
      Condition: {
        StringLike: {
          "ssm:resourceTag/aws:ssmmessages:session-id": {
            "Fn::Join": ["", [{ "Fn::GetAtt": [brokerRole, "RoleId"] }, ":*"]],
          },
        },
      },
      Effect: "Allow",
      Resource: {
        "Fn::Join": [
          "",
          [
            "arn:",
            { Ref: "AWS::Partition" },
            ":ssm:us-east-1:",
            { Ref: "AWS::AccountId" },
            ":session/*",
          ],
        ],
      },
    },
  ]);
  const [document] = Object.keys(Resources).filter(
    (id) => Resources[id].Type === "AWS::SSM::Document",
  );
  assert.deepEqual(Outputs.SessionDocument.Value, { Ref: document });
});

/** A resource of the test deployment's, by its type and its name. */
const testNamed = (type, name) => {
  const { Resources } = template("zae-tunnel-test");
  return Object.entries(Resources).find(
    ([, { Type, Properties }]) =>
      Type === type &&
      (Properties.RoleName ?? Properties.ManagedPolicyName) === name,
  );
};

test("the pairings' run signs in as a user of its own, and is told its user and the node role of AWS's agent", () => {
  const { Resources, Outputs } = template("zae-tunnel-test");
  const [pool] = Object.keys(Resources).filter(
    (id) => Resources[id].Type === "AWS::Cognito::UserPool",
  );
  const users = Object.values(Resources)
    .filter(({ Type }) => Type === "AWS::Cognito::UserPoolUser")
    .map(({ Properties }) => Properties);
  const [nodeRole] = testNamed(
    "AWS::IAM::Role",
    "PowerUserPB-zae-tunnel-test-pairings-node-us-east-1",
  );

  // Not the examples' users, whose tunnels the examples' runs remove.
  assert.deepEqual(
    users.map(({ Username }) => Username),
    [
      "examples-linux@example.invalid",
      "examples-windows@example.invalid",
      "examples-macos@example.invalid",
      "pairings@example.invalid",
    ],
  );
  assert.deepEqual(users[3], {
    UserPoolId: { Ref: pool },
    Username: "pairings@example.invalid",
    UserAttributes: [
      { Name: "email", Value: "pairings@example.invalid" },
      { Name: "email_verified", Value: "true" },
    ],
    MessageAction: "SUPPRESS",
  });
  assert.equal(Outputs.PairingsUser.Value, "pairings@example.invalid");
  assert.deepEqual(Outputs.PairingsUserPoolId.Value, { Ref: pool });
  assert.deepEqual(Outputs.PairingsNodeRole.Value, { Ref: nodeRole });
});

test("AWS's agent registers with a role as small as a tunnel's node's, without the call to the broker", () => {
  const name = "PowerUserPB-zae-tunnel-test-pairings-node-us-east-1";
  const [, role] = testNamed("AWS::IAM::Role", name);
  const [policyId, policy] = testNamed("AWS::IAM::ManagedPolicy", name);

  assert.deepEqual(role.Properties.AssumeRolePolicyDocument.Statement, [
    {
      Action: "sts:AssumeRole",
      Effect: "Allow",
      Principal: { Service: "ssm.amazonaws.com" },
      Condition: {
        StringEquals: { "aws:SourceAccount": { Ref: "AWS::AccountId" } },
      },
    },
  ]);
  assert.deepEqual(role.Properties.ManagedPolicyArns, [{ Ref: policyId }]);
  assert.deepEqual(policy.Properties.PolicyDocument.Statement, [
    {
      Action: [
        "ssm:UpdateInstanceInformation",
        "ssmmessages:CreateControlChannel",
        "ssmmessages:CreateDataChannel",
        "ssmmessages:OpenControlChannel",
        "ssmmessages:OpenDataChannel",
      ],
      Effect: "Allow",
      Resource: "*",
    },
  ]);
});

test("the pairings' role is GitHub Actions' in the pairings' workflow on main alone, and reaches AWS's agent's node and the test deployment's with AWS's document for a port", () => {
  const { Resources } = template("zae-tunnel-test");
  const name = "PowerUserPB-zae-tunnel-test-pairings-us-east-1";
  const [, role] = testNamed("AWS::IAM::Role", name);
  const [policyId, policy] = testNamed("AWS::IAM::ManagedPolicy", name);
  const [nodeRole] = testNamed(
    "AWS::IAM::Role",
    "PowerUserPB-zae-tunnel-test-pairings-node-us-east-1",
  );
  const [pool] = Object.keys(Resources).filter(
    (id) => Resources[id].Type === "AWS::Cognito::UserPool",
  );
  const issuer = "token.actions.githubusercontent.com";
  const ssm = (account, resource) => ({
    "Fn::Join": [
      "",
      account
        ? [
            "arn:",
            { Ref: "AWS::Partition" },
            ":ssm:us-east-1:",
            { Ref: "AWS::AccountId" },
            `:${resource}`,
          ]
        : ["arn:", { Ref: "AWS::Partition" }, `:ssm:us-east-1::${resource}`],
    ],
  });
  const tagged = { Null: { "ssm:resourceTag/zae-tunnel-pairing": "false" } };
  const tagging = { Null: { "aws:RequestTag/zae-tunnel-pairing": "false" } };
  const checked = {
    BoolIfExists: { "ssm:SessionDocumentAccessCheck": "true" },
  };
  const nodeArn = { "Fn::GetAtt": [nodeRole, "Arn"] };

  assert.deepEqual(role.Properties.AssumeRolePolicyDocument.Statement, [
    {
      Action: "sts:AssumeRoleWithWebIdentity",
      Effect: "Allow",
      Principal: {
        Federated: {
          "Fn::Join": [
            "",
            [
              "arn:",
              { Ref: "AWS::Partition" },
              ":iam::",
              { Ref: "AWS::AccountId" },
              `:oidc-provider/${issuer}`,
            ],
          ],
        },
      },
      Condition: {
        StringEquals: {
          [`${issuer}:aud`]: "sts.amazonaws.com",
          [`${issuer}:sub`]:
            "repo:zeroae@11018406/zae-tunnel@1480117930:ref:refs/heads/main",
          [`${issuer}:job_workflow_ref`]:
            "zeroae/zae-tunnel/.github/workflows/pairings.yml@refs/heads/main",
        },
      },
    },
  ]);
  assert.deepEqual(role.Properties.ManagedPolicyArns, [{ Ref: policyId }]);
  assert.deepEqual(policy.Properties.PolicyDocument.Statement, [
    {
      Action: "cognito-idp:AdminSetUserPassword",
      Effect: "Allow",
      Resource: { "Fn::GetAtt": [pool, "Arn"] },
    },
    {
      Action: "cloudformation:DescribeStacks",
      Effect: "Allow",
      Resource: { Ref: "AWS::StackId" },
    },
    {
      Action: [
        "ssm:DeleteActivation",
        "ssm:DescribeActivations",
        "ssm:DescribeInstanceInformation",
        "ssm:DescribeSessions",
      ],
      Effect: "Allow",
      Resource: "*",
    },
    {
      Action: "ssm:CreateActivation",
      Condition: tagging,
      Effect: "Allow",
      Resource: "*",
    },
    {
      Action: "ssm:AddTagsToResource",
      Condition: tagging,
      Effect: "Allow",
      Resource: nodeArn,
    },
    {
      Action: "iam:PassRole",
      Condition: {
        StringEquals: { "iam:PassedToService": "ssm.amazonaws.com" },
      },
      Effect: "Allow",
      Resource: nodeArn,
    },
    {
      Action: "ssm:DeregisterManagedInstance",
      Condition: tagged,
      Effect: "Allow",
      Resource: ssm(true, "managed-instance/*"),
    },
    {
      Action: "ssm:StartSession",
      Condition: { ...tagged, ...checked },
      Effect: "Allow",
      Resource: ssm(true, "managed-instance/*"),
    },
    {
      Action: "ssm:StartSession",
      Condition: {
        StringEquals: { "ssm:resourceTag/zae-tunnel-deployment": "test" },
        ...checked,
      },
      Effect: "Allow",
      Resource: ssm(true, "managed-instance/*"),
    },
    {
      Action: "ssm:StartSession",
      Effect: "Allow",
      Resource: ssm(false, "document/AWS-StartPortForwardingSession"),
    },
    {
      Action: "ssm:TerminateSession",
      Condition: {
        StringEquals: {
          "ssm:resourceTag/aws:ssmmessages:session-id": "${aws:userid}",
        },
      },
      Effect: "Allow",
      Resource: ssm(true, "session/*"),
    },
  ]);
});

test("the construct holds nothing of the pairings', which our CDK app alone has", () => {
  const app = new App();
  const stack = new Stack(app, "bare", { env: { region: "us-east-1" } });
  new Broker(stack, "Bare");
  const text = JSON.stringify(Template.fromStack(stack).toJSON());

  assert.doesNotMatch(text, /pairing|AWS-StartPortForwardingSession/i);
  assert.match(
    JSON.stringify(template("zae-tunnel-test")),
    /PowerUserPB-zae-tunnel-test-pairings-us-east-1/,
  );
});
