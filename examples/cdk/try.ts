// The app of the first tunnel's walk (docs/try.md): a deployment its last step deletes whole.
import { Broker } from "@zeroae/zae-tunnel-cdk";
import { App, CfnOutput, Stack } from "aws-cdk-lib";

const app = new App();
const stack = new Stack(app, "zae-tunnel-try", {
  env: { region: "us-east-1" },
});
const broker = new Broker(stack, "try", { disposable: true });
new CfnOutput(stack, "BrokerUrl", { value: broker.url });
