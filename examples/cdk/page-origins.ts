// The same deployment, with a page at https://app.example.com that signs its people in.
import { Broker, BrokerIssuer } from "@zeroae/zae-tunnel-cdk";
import { App, Stack } from "aws-cdk-lib";

const app = new App();
const stack = new Stack(app, "zae-tunnel-home", {
  env: { region: "us-east-1" },
});
new Broker(stack, "home", {
  issuer: BrokerIssuer.ownPool({
    pageRedirects: ["https://app.example.com/"],
  }),
  pageOrigins: ["https://app.example.com"],
});
