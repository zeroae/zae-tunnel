import { Broker } from "@zeroae/zae-tunnel-cdk";
import { App, CfnOutput, Stack } from "aws-cdk-lib";

const stack = new Stack(new App(), "ZaeTunnelIamPrototype");
const broker = new Broker(stack, "iam-prototype", { iamAuthentication: true });
new CfnOutput(stack, "BrokerUrl", { value: broker.url });
