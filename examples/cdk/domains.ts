// The same deployment at a domain name of your own, with a Route 53 alias record that
// leads to it. The certificate and the zone are ones you have already.
import { Broker } from "@zeroae/zae-tunnel-cdk";
import { App, Stack } from "aws-cdk-lib";
import { Certificate } from "aws-cdk-lib/aws-certificatemanager";
import { ARecord, HostedZone, RecordTarget } from "aws-cdk-lib/aws-route53";
import { ApiGatewayv2DomainProperties } from "aws-cdk-lib/aws-route53-targets";

const app = new App();
const stack = new Stack(app, "zae-tunnel-home", {
  env: { region: "us-east-1" },
});
const certificate = Certificate.fromCertificateArn(
  stack,
  "Certificate",
  "arn:aws:acm:us-east-1:111122223333:certificate/0123abcd-01ab-01ab-01ab-0123456789ab",
);
const zone = HostedZone.fromHostedZoneAttributes(stack, "Zone", {
  hostedZoneId: "Z0123456789ABCDEFGHIJ",
  zoneName: "example.com",
});
const broker = new Broker(stack, "home", {
  domains: [{ domainName: "tunnel.example.com", certificate }],
});
const [domain] = broker.domainNames;
new ARecord(stack, "Record", {
  zone,
  recordName: "tunnel.example.com",
  target: RecordTarget.fromAlias(
    new ApiGatewayv2DomainProperties(
      domain.regionalDomainName,
      domain.regionalHostedZoneId,
    ),
  ),
});
