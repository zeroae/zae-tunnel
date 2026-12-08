// Replace the example GUIDs and page addresses with the operator’s registrations.
import { Broker } from "@zeroae/zae-tunnel-cdk";
import { App, CfnOutput, Stack } from "aws-cdk-lib";

const app = new App();
const stack = new Stack(app, "zae-tunnel-home", {
  env: { region: "us-east-1" },
});
const broker = new Broker(stack, "home", {
  entra: {
    tenantId: "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
    apiId: "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb",
    clientId: "cccccccc-cccc-cccc-cccc-cccccccccccc",
  },
  pageOrigins: ["https://app.example.com"],
  pageRedirects: ["https://app.example.com/tunnel"],
});
new CfnOutput(stack, "BrokerUrl", { value: broker.url });
