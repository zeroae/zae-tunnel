// The same deployment, whose people sign in at an OpenID Connect issuer that it does not
// run, where the operator registered a client for zae-tunnel's clients beforehand. The
// broker is given the issuer's URL and that client's id, and nothing else of it.
import { Broker, BrokerIssuer } from "@zeroae/zae-tunnel-cdk";
import { App, CfnOutput, Stack } from "aws-cdk-lib";

const app = new App();
const stack = new Stack(app, "zae-tunnel-home", {
  env: { region: "us-east-1" },
});
// `cdk deploy -c issuer=<URL>` takes another issuer.
const issuer: string =
  app.node.tryGetContext("issuer") ?? "https://login.example.com/realms/acme";
const broker = new Broker(stack, "home", {
  issuer: BrokerIssuer.at(issuer, { clientId: "zae-tunnel" }),
});
new CfnOutput(stack, "BrokerUrl", { value: broker.url });
