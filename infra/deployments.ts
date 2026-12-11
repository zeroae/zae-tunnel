import { Broker, BrokerIssuer, type BrokerProps } from "@zeroae/zae-tunnel-cdk";
import {
  type App,
  CfnOutput,
  CfnParameter,
  Duration,
  Stack,
  Token,
} from "aws-cdk-lib";
import {
  Certificate,
  CertificateValidation,
} from "aws-cdk-lib/aws-certificatemanager";
import { CfnUserPoolUser, type UserPool } from "aws-cdk-lib/aws-cognito";
import {
  AccountRootPrincipal,
  ManagedPolicy,
  PolicyStatement,
  Role,
  ServicePrincipal,
} from "aws-cdk-lib/aws-iam";
import { ARecord, HostedZone, RecordTarget } from "aws-cdk-lib/aws-route53";
import { ApiGatewayv2DomainProperties } from "aws-cdk-lib/aws-route53-targets";
import type { CfnDocument } from "aws-cdk-lib/aws-ssm";
import { Construct } from "constructs";
import { boundary, NAME_FORMAT, ourStack } from "./account.ts";
import {
  alsoAssumedBy,
  RELEASES,
  workflowPrincipal,
} from "./github-actions.ts";

/**
 * The users that the runs of the examples sign in as, one for each system, by the name of
 * its output, so that runs on Linux, Windows and macOS go at once: each sign-in of a run
 * gives its user a fresh password, and a run waits for the user's other tunnels
 * (scripts/examples/parts.mjs, `examplesUser`). No message is sent to any.
 */
const EXAMPLES_USERS = {
  Linux: "examples-linux@example.invalid",
  Windows: "examples-windows@example.invalid",
  Macos: "examples-macos@example.invalid",
};

/** The user that the pairings' run signs in as, so that it and the examples' runs
 * never remove each other's tunnels. No message is sent to it. */
const PAIRINGS_USER = "pairings@example.invalid";

/**
 * The tag of an activation of the pairings' run, and of the node of AWS's agent that
 * registers with it (scripts/pairings/aws.mjs).
 */
const PAIRING_TAG = "zae-tunnel-pairing";

/** The tag of a deployment's own, with its id, on each of its tunnels' nodes. */
const DEPLOYMENT_TAG = "zae-tunnel-deployment";

/** AWS's own document for a session to a port, which both of AWS's ends use. */
const PORT_DOCUMENT = "AWS-StartPortForwardingSession";

/**
 * Where the browser example's page is served, by its run after each merge to `main`
 * (examples/browser/address.mjs), and by a person who runs it by hand.
 */
const TEST_PAGE = "http://localhost:8080";

/** Our own deployments of zae-tunnel, each a stack of its own. */
export function deployments(app: App): void {
  const stack = ourStack(app, "test");
  const broker = deployment(stack, "test", {
    disposable: true,
    // So that a test of a few minutes outlasts some grants.
    grantLife: Duration.minutes(2),
    issuer: BrokerIssuer.ownPool({ pageRedirects: [`${TEST_PAGE}/`] }),
    pageOrigins: [TEST_PAGE],
  });
  sessionCheck(stack, broker);
  examples(stack, broker);
  pairings(stack, broker, "test");
  real(app);
}

function real(app: App): void {
  const stack = ourStack(app, "real");
  const zone = HostedZone.fromHostedZoneAttributes(stack, "Zone", {
    zoneName: "dev.zeroae.com",
    // A lookup would ask the account at synth, and keep its id in the repository.
    hostedZoneId: new CfnParameter(stack, "HostedZoneId", {
      type: "AWS::Route53::HostedZone::Id",
      description: "The id of the public hosted zone dev.zeroae.com",
    }).valueAsString,
  });
  const domainName = `tunnel.${zone.zoneName}`;
  const certificate = new Certificate(stack, "Certificate", {
    domainName,
    validation: CertificateValidation.fromDns(zone),
  });
  const broker = deployment(stack, "real", {
    domains: [{ domainName, certificate }],
  });
  // So that a first deploy with the wrong zone fails before anything is protected.
  broker.node.addDependency(certificate);
  const [domain] = broker.domainNames;
  new ARecord(stack, "Record", {
    zone,
    recordName: domainName,
    target: RecordTarget.fromAlias(
      new ApiGatewayv2DomainProperties(
        domain.regionalDomainName,
        domain.regionalHostedZoneId,
      ),
    ),
  });
}

/**
 * A role with what the broker's role says of starting sessions, and nothing else, for
 * the check that AWS refuses all the others. It is the broker's own words, so that the
 * check is of them.
 */
function sessionCheck(stack: Stack, broker: Broker): void {
  const name = NAME_FORMAT.replace(
    "{name}",
    `${stack.stackName}-session-check-${stack.region}`,
  );
  const scope = new Construct(stack, "SessionCheck");
  const role = new Role(scope, "Role", {
    roleName: name,
    // Whoever of the account may assume roles.
    assumedBy: new AccountRootPrincipal(),
    permissionsBoundary: boundary(scope),
    managedPolicies: [
      new ManagedPolicy(scope, "Policy", {
        managedPolicyName: name,
        statements: sessionStarts(stack, broker),
      }),
    ],
  });
  new CfnOutput(stack, "SessionCheckRoleArn", { value: role.roleArn });
}

/** What the broker's role says of starting sessions, in its own words. */
function sessionStarts(stack: Stack, broker: Broker): PolicyStatement[] {
  const policy = broker.node.findChild("BrokerPolicy") as ManagedPolicy;
  const { Statement } = stack.resolve(policy.document) as {
    Statement: { Action: string | string[]; Resource: unknown }[];
  };
  return Statement.filter(({ Action }) => Action === "ssm:StartSession").map(
    (statement) =>
      PolicyStatement.fromJson({
        ...statement,
        // It names the partition and the account, which CloudFormation fills in.
        Resource: Token.asString(statement.Resource),
      }),
  );
}

/**
 * What the runs of the examples need: a user of the test deployment's for each system to
 * sign in as, and a role that GitHub Actions assumes on `main`, with which a run gives
 * its system's user a fresh password and checks what AWS lists. The full list (#88) also acts as the
 * account's own credentials do: it starts a session as the broker may, the stranger's,
 * and ends one that the broker started, and no other.
 */
function examples(stack: Stack, broker: Broker) {
  const pool = broker.node.findChild("UserPool") as UserPool;
  const brokerRole = broker.node.findChild("BrokerRole") as Role;
  const scope = new Construct(stack, "Examples");
  for (const [system, username] of Object.entries(EXAMPLES_USERS)) {
    testUser(new Construct(scope, system), pool, username);
  }
  // A run of the examples' workflow on main, which deploy-test.yml starts after each
  // deploy. The deploy role lets in no job of this workflow, whose programs
  // dependencies built.
  // Its session lasts as long as the longest run's job, 266 minutes: a release's full
  // list, which gives way to another run's tunnel before it calls AWS again
  // (.github/workflows/examples.yml, whose run asks for its job's time).
  const { role, name } = runRole(scope, "examples", "examples.yml", {
    maxSessionDuration: Duration.minutes(266),
  });
  // And the runs a release calls on its tag, before it publishes or deploys anything
  // (.github/workflows/release.yml): the examples' workflow at that same tag.
  alsoAssumedBy(role, workflowPrincipal(scope, RELEASES, "examples.yml"));
  role.addManagedPolicy(
    new ManagedPolicy(scope, "Policy", {
      managedPolicyName: name,
      statements: [
        // Each system's user: IAM names no user of a pool, so it lets in the pairings'
        // too, whose password no run of the examples sets.
        new PolicyStatement({
          actions: ["cognito-idp:AdminSetUserPassword"],
          resources: [pool.userPoolArn],
        }),
        new PolicyStatement({
          actions: ["cloudformation:DescribeStacks"],
          resources: [stack.stackId],
        }),
        new PolicyStatement({
          actions: ["ssm:DescribeInstanceInformation", "ssm:DescribeSessions"],
          resources: ["*"],
        }),
        ...sessionStarts(stack, broker),
        // A session that the test broker's role started, and no other: AWS tags each
        // session with the `aws:userid` of whoever started it, which for a role is
        // its id, then the name of its session.
        new PolicyStatement({
          actions: ["ssm:TerminateSession"],
          resources: [
            stack.formatArn({ service: "ssm", resource: "session/*" }),
          ],
          conditions: {
            StringLike: {
              "ssm:resourceTag/aws:ssmmessages:session-id": `${brokerRole.roleId}:*`,
            },
          },
        }),
      ],
    }),
  );
  const document = broker.node.findChild("SessionDocument") as CfnDocument;
  new CfnOutput(stack, "SessionDocument", { value: document.ref });
  for (const [system, username] of Object.entries(EXAMPLES_USERS)) {
    new CfnOutput(stack, `ExamplesUser${system}`, { value: username });
  }
  new CfnOutput(stack, "ExamplesUserPoolId", { value: pool.userPoolId });
}

/**
 * What the pairings' run needs (.github/workflows/pairings.yml): a user of the test
 * deployment's to sign in as, as the examples' run has; the role that AWS's agent
 * registers with, on a machine of the run's; and a role that GitHub Actions assumes in
 * that workflow on `main`, with which the run gives the user a fresh password, registers
 * AWS's agent, starts sessions to both agents and checks what AWS lists. Only our tests
 * need these, so they are here and not in the construct.
 */
function pairings(stack: Stack, broker: Broker, deployment: string) {
  const pool = broker.node.findChild("UserPool") as UserPool;
  const scope = new Construct(stack, "Pairings");
  testUser(scope, pool, PAIRINGS_USER);
  const ssm = (resource: string, account = stack.account) =>
    stack.formatArn({ service: "ssm", resource, account });

  // As small as the construct's own node role, without the call to the broker: AWS's
  // agent registers, stays online and serves sessions with it (#90, measured with the
  // test deployment's node role on 2026-12-04).
  const nodeName = NAME_FORMAT.replace(
    "{name}",
    `${stack.stackName}-pairings-node-${stack.region}`,
  );
  const nodeScope = new Construct(scope, "Node");
  const node = new Role(nodeScope, "Role", {
    roleName: nodeName,
    permissionsBoundary: boundary(nodeScope),
    assumedBy: new ServicePrincipal("ssm.amazonaws.com", {
      conditions: { StringEquals: { "aws:SourceAccount": stack.account } },
    }),
  });
  node.addManagedPolicy(
    new ManagedPolicy(nodeScope, "Policy", {
      managedPolicyName: nodeName,
      statements: [
        new PolicyStatement({
          actions: [
            "ssm:UpdateInstanceInformation",
            "ssmmessages:CreateControlChannel",
            "ssmmessages:CreateDataChannel",
            "ssmmessages:OpenControlChannel",
            "ssmmessages:OpenDataChannel",
          ],
          resources: ["*"],
        }),
      ],
    }),
  );

  const { role, name } = runRole(scope, "pairings", "pairings.yml");
  const tagged = { Null: { [`ssm:resourceTag/${PAIRING_TAG}`]: "false" } };
  const tagging = { Null: { [`aws:RequestTag/${PAIRING_TAG}`]: "false" } };
  const checked = {
    BoolIfExists: { "ssm:SessionDocumentAccessCheck": "true" },
  };
  role.addManagedPolicy(
    new ManagedPolicy(scope, "Policy", {
      managedPolicyName: name,
      statements: [
        new PolicyStatement({
          actions: ["cognito-idp:AdminSetUserPassword"],
          resources: [pool.userPoolArn],
        }),
        new PolicyStatement({
          actions: ["cloudformation:DescribeStacks"],
          resources: [stack.stackId],
        }),
        // None of these takes a resource of its own.
        new PolicyStatement({
          actions: [
            "ssm:DeleteActivation",
            "ssm:DescribeActivations",
            "ssm:DescribeInstanceInformation",
            "ssm:DescribeSessions",
          ],
          resources: ["*"],
        }),
        // An activation for AWS's agent, with the run's tag and the node role above
        // alone. Tagging it needs the second, on the role it is given, as the
        // construct's broker found.
        new PolicyStatement({
          actions: ["ssm:CreateActivation"],
          resources: ["*"],
          conditions: tagging,
        }),
        new PolicyStatement({
          actions: ["ssm:AddTagsToResource"],
          resources: [node.roleArn],
          conditions: tagging,
        }),
        new PolicyStatement({
          actions: ["iam:PassRole"],
          resources: [node.roleArn],
          conditions: {
            StringEquals: { "iam:PassedToService": "ssm.amazonaws.com" },
          },
        }),
        // The node of AWS's agent, and no other.
        new PolicyStatement({
          actions: ["ssm:DeregisterManagedInstance"],
          resources: [ssm("managed-instance/*")],
          conditions: tagged,
        }),
        // Sessions to that node and to the test deployment's own, with AWS's document
        // for a port alone. Our agent serves only a service with plain access.
        new PolicyStatement({
          actions: ["ssm:StartSession"],
          resources: [ssm("managed-instance/*")],
          conditions: { ...tagged, ...checked },
        }),
        new PolicyStatement({
          actions: ["ssm:StartSession"],
          resources: [ssm("managed-instance/*")],
          conditions: {
            StringEquals: {
              [`ssm:resourceTag/${DEPLOYMENT_TAG}`]: deployment,
            },
            ...checked,
          },
        }),
        new PolicyStatement({
          actions: ["ssm:StartSession"],
          resources: [ssm(`document/${PORT_DOCUMENT}`, "")],
        }),
        // Only those that this role itself started.
        new PolicyStatement({
          actions: ["ssm:TerminateSession"],
          resources: [ssm("session/*")],
          conditions: {
            StringEquals: {
              "ssm:resourceTag/aws:ssmmessages:session-id": "${aws:userid}",
            },
          },
        }),
      ],
    }),
  );
  new CfnOutput(stack, "PairingsUser", { value: PAIRINGS_USER });
  new CfnOutput(stack, "PairingsUserPoolId", { value: pool.userPoolId });
  new CfnOutput(stack, "PairingsNodeRole", { value: node.roleName });
}

/** A user of a test deployment's that a run signs in as. No message is sent to it. */
function testUser(scope: Construct, pool: UserPool, username: string) {
  new CfnUserPoolUser(scope, "User", {
    userPoolId: pool.userPoolId,
    username,
    userAttributes: [
      { name: "email", value: username },
      // Signing in by email needs it, and nothing is sent to check it.
      { name: "email_verified", value: "true" },
    ],
    messageAction: "SUPPRESS",
  });
}

/**
 * The role of a run that GitHub Actions starts in one workflow of ours, on `main`. The
 * subject of a tag's ends in its ref, a pull request's in `:pull_request` and that of a
 * job with an environment in its name. Its session lasts an hour unless `maxSessionDuration`
 * says longer.
 */
function runRole(
  scope: Construct,
  purpose: string,
  workflow: string,
  { maxSessionDuration }: { maxSessionDuration?: Duration } = {},
) {
  const stack = Stack.of(scope);
  const name = NAME_FORMAT.replace(
    "{name}",
    `${stack.stackName}-${purpose}-${stack.region}`,
  );
  const role = new Role(scope, "Role", {
    roleName: name,
    permissionsBoundary: boundary(scope),
    assumedBy: workflowPrincipal(scope, "refs/heads/main", workflow),
    maxSessionDuration,
  });
  return { role, name };
}

function deployment(stack: Stack, id: string, settings?: BrokerProps): Broker {
  const broker = new Broker(stack, id, {
    ...settings,
    roleNameFormat: NAME_FORMAT,
    policyNameFormat: NAME_FORMAT,
    permissionsBoundary: boundary(stack),
  });
  new CfnOutput(stack, "BrokerUrl", { value: broker.url });
  return broker;
}
