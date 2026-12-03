import { Broker, type BrokerProps } from "@zeroae/zae-tunnel-cdk";
import { type App, CfnOutput, CfnParameter, type Stack } from "aws-cdk-lib";
import {
  Certificate,
  CertificateValidation,
} from "aws-cdk-lib/aws-certificatemanager";
import { ARecord, HostedZone, RecordTarget } from "aws-cdk-lib/aws-route53";
import { ApiGatewayv2DomainProperties } from "aws-cdk-lib/aws-route53-targets";
import { boundary, NAME_FORMAT, ourStack } from "./account.ts";

/** Where the page that the tests open in a browser is served. */
const TEST_PAGE = "http://localhost:8080";

/** Our own deployments of zae-tunnel, each a stack of its own. */
export function deployments(app: App): void {
  deployment(ourStack(app, "test"), "test", {
    disposable: true,
    pageRedirects: [`${TEST_PAGE}/`],
    pageOrigins: [TEST_PAGE],
  });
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
