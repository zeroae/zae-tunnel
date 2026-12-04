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
import {
  AccountRootPrincipal,
  ManagedPolicy,
  PolicyStatement,
  Role,
} from "aws-cdk-lib/aws-iam";
import { ARecord, HostedZone, RecordTarget } from "aws-cdk-lib/aws-route53";
import { ApiGatewayv2DomainProperties } from "aws-cdk-lib/aws-route53-targets";
import { Construct } from "constructs";
import { boundary, NAME_FORMAT, ourStack } from "./account.ts";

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
