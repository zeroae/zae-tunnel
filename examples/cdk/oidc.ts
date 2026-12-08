// The broker trusts the operator's existing realm. The realm registers the page's redirects.
import { Broker } from "@zeroae/zae-tunnel-cdk";
import { App, Stack } from "aws-cdk-lib";
import { Certificate } from "aws-cdk-lib/aws-certificatemanager";

const app = new App();
const stack = new Stack(app, "zae-tunnel-work", {
  env: { region: "us-east-1" },
});
const certificate = Certificate.fromCertificateArn(
  stack,
  "Certificate",
  "arn:aws:acm:us-east-1:111122223333:certificate/0123abcd-01ab-01ab-01ab-0123456789ab",
);
new Broker(stack, "work", {
  domains: [{ domainName: "tunnel.example.com", certificate }],
  pageOrigins: ["https://app.example.com"],
  oidc: {
    issuer: "https://id.example.com/realms/work",
    clientId: "zae-tunnel-cli",
    scope: "tunnels",
    claims: {
      subject: "sub",
      client: "azp",
      tokenKind: "typ",
      accessValue: "Bearer",
    },
  },
});
