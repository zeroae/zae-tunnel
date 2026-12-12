// The same deployment, whose people sign in at an issuer outside it, given by its URL.
import { Broker, BrokerIssuer } from "@zeroae/zae-tunnel-cdk";
import { App, CfnOutput, Stack } from "aws-cdk-lib";

const app = new App();
const stack = new Stack(app, "zae-tunnel-home", {
  env: { region: "us-east-1" },
});
const broker = new Broker(stack, "home", {
  issuer: BrokerIssuer.at("https://issuer.example.com", {
    otherScopes: ["offline_access"],
  }),
});
new CfnOutput(stack, "BrokerUrl", { value: broker.url });
