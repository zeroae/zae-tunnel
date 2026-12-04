import { Broker, type BrokerProps } from "@zeroae/zae-tunnel-cdk";
import {
  type App,
  CfnOutput,
  CfnParameter,
  Duration,
  type Stack,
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
  WebIdentityPrincipal,
} from "aws-cdk-lib/aws-iam";
import { ARecord, HostedZone, RecordTarget } from "aws-cdk-lib/aws-route53";
import { ApiGatewayv2DomainProperties } from "aws-cdk-lib/aws-route53-targets";
import { Construct } from "constructs";
import { boundary, NAME_FORMAT, ourStack } from "./account.ts";
import { ISSUER, REPOSITORY, WORKFLOWS } from "./github-actions.ts";

/** The user that the run of the examples signs in as. No message is sent to it. */
const EXAMPLES_USER = "examples@example.invalid";

/** Where the page that the tests open in a browser is served. */
const TEST_PAGE = "http://localhost:8080";

/** Our own deployments of zae-tunnel, each a stack of its own. */
export function deployments(app: App): void {
  const stack = ourStack(app, "test");
  const broker = deployment(stack, "test", {
    disposable: true,
    // So that a test of a few minutes outlasts some grants.
    grantLife: Duration.minutes(2),
    pageRedirects: [`${TEST_PAGE}/`],
    pageOrigins: [TEST_PAGE],
  });
  sessionCheck(stack, broker);
  examples(stack, broker);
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
  const policy = broker.node.findChild("BrokerPolicy") as ManagedPolicy;
  const { Statement } = stack.resolve(policy.document) as {
    Statement: { Action: string | string[]; Resource: unknown }[];
  };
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
        statements: Statement.filter(
          ({ Action }) => Action === "ssm:StartSession",
        ).map((statement) =>
          PolicyStatement.fromJson({
            ...statement,
            // It names the partition and the account, which CloudFormation fills in.
            Resource: Token.asString(statement.Resource),
          }),
        ),
      }),
    ],
  });
  new CfnOutput(stack, "SessionCheckRoleArn", { value: role.roleArn });
}

/**
 * What the run of the examples after each merge to `main` needs: a user of the test
 * deployment's to sign in as, and a role that GitHub Actions assumes on `main`, with
 * which the run gives that user a fresh password and checks what AWS lists.
 */
function examples(stack: Stack, broker: Broker) {
  const pool = broker.node.findChild("UserPool") as UserPool;
  const scope = new Construct(stack, "Examples");
  new CfnUserPoolUser(scope, "User", {
    userPoolId: pool.userPoolId,
    username: EXAMPLES_USER,
    userAttributes: [
      { name: "email", value: EXAMPLES_USER },
      // Signing in by email needs it, and nothing is sent to check it.
      { name: "email_verified", value: "true" },
    ],
    messageAction: "SUPPRESS",
  });
  const name = NAME_FORMAT.replace(
    "{name}",
    `${stack.stackName}-examples-${stack.region}`,
  );
  const role = new Role(scope, "Role", {
    roleName: name,
    permissionsBoundary: boundary(scope),
    // A run of the examples' workflow on main, which deploy-test.yml starts after each
    // deploy. The subject of a tag's ends in its ref, a pull request's in
    // `:pull_request` and that of a job with an environment in its name. The deploy
    // role lets in no job of this workflow, whose programs dependencies built.
    assumedBy: new WebIdentityPrincipal(
      stack.formatArn({
        service: "iam",
        region: "",
        resource: "oidc-provider",
        resourceName: ISSUER,
      }),
      {
        StringEquals: {
          [`${ISSUER}:aud`]: "sts.amazonaws.com",
          [`${ISSUER}:sub`]: `${REPOSITORY}:ref:refs/heads/main`,
          [`${ISSUER}:job_workflow_ref`]: `${WORKFLOWS}/examples.yml@refs/heads/main`,
        },
      },
    ),
  });
  role.addManagedPolicy(
    new ManagedPolicy(scope, "Policy", {
      managedPolicyName: name,
      statements: [
        // IAM names no user of a pool: the test pool has no other that a run needs.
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
      ],
    }),
  );
  new CfnOutput(stack, "ExamplesUser", { value: EXAMPLES_USER });
  new CfnOutput(stack, "ExamplesUserPoolId", { value: pool.userPoolId });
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
