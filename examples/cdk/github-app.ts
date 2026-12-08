// An organization-owned GitHub App with one browser page and the native CLI.
import { Broker } from "@zeroae/zae-tunnel-cdk";
import { App, CfnOutput, Stack } from "aws-cdk-lib";

const app = new App();
const stack = new Stack(app, "zae-tunnel-engineering", {
  env: { region: "us-east-1" },
});
const broker = new Broker(stack, "engineering", {
  githubApp: { organization: "example-org", teams: ["tunnel-operators"] },
  pageOrigins: ["https://app.example.com"],
  pageRedirects: ["https://app.example.com/"],
});
new CfnOutput(stack, "BrokerUrl", { value: broker.url });
