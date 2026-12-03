import { Broker } from "@zeroae/zae-tunnel-cdk";
import { type App, CfnOutput, Stack } from "aws-cdk-lib";
import { ManagedPolicy } from "aws-cdk-lib/aws-iam";

/** Our own deployments of zae-tunnel, each a stack of its own. */
export function deployments(app: App): void {
  deployment(app, "test");
}

function deployment(app: App, id: string): void {
  const stack = new Stack(app, `zae-tunnel-${id}`, {
    // The account is whichever one the CDK CLI is signed in to.
    env: { account: process.env.CDK_DEFAULT_ACCOUNT, region: "us-east-1" },
  });
  const broker = new Broker(stack, id, {
    // What the account requires of a role and a policy.
    roleNameFormat: "PowerUserPB-{name}",
    policyNameFormat: "PowerUserPB-{name}",
    permissionsBoundary: ManagedPolicy.fromManagedPolicyName(
      stack,
      "Boundary",
      "ZAEPowerUserBoundary",
    ),
  });
  new CfnOutput(stack, "BrokerUrl", { value: broker.url });
}
