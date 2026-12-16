// PROTOTYPE #480, throwaway: stacks zae-tunnel-proto-480-*, tagged zae-tunnel-prototype=480.
import { Broker, BrokerIssuer } from "@zeroae/zae-tunnel-cdk";
import { App, CfnOutput, RemovalPolicy, Stack, Tags } from "aws-cdk-lib";
import { CfnUserPoolUser, type UserPool } from "aws-cdk-lib/aws-cognito";
import { ManagedPolicy } from "aws-cdk-lib/aws-iam";
import { Bucket } from "aws-cdk-lib/aws-s3";
import { edgeStack } from "./edge.ts";

const app = new App();
const stack = (id: string) => {
  const s = new Stack(app, `zae-tunnel-proto-480-${id}`, {
    env: { account: process.env.CDK_DEFAULT_ACCOUNT, region: "us-east-1" },
  });
  Tags.of(s).add("zae-tunnel-prototype", "480");
  return s;
};

// The broker, with its own pool and one throwaway user.
const b = stack("broker");
const broker = new Broker(b, "proto", {
  disposable: true,
  roleNameFormat: "PowerUserPB-{name}",
  policyNameFormat: "PowerUserPB-{name}",
  permissionsBoundary: ManagedPolicy.fromManagedPolicyName(b, "Boundary", "ZAEPowerUserBoundary"),
  issuer: BrokerIssuer.ownPool({}),
});
const pool = broker.node.findChild("UserPool") as UserPool;
new CfnUserPoolUser(b, "User", {
  userPoolId: pool.userPoolId,
  username: "proto480@example.invalid",
  userAttributes: [
    { name: "email", value: "proto480@example.invalid" },
    { name: "email_verified", value: "true" },
  ],
  messageAction: "SUPPRESS",
});
new CfnOutput(b, "BrokerUrl", { value: broker.url });
new CfnOutput(b, "UserPoolId", { value: pool.userPoolId });

// The bucket the machine reads its programs from at its first boot.
const base = stack("base");
const bucket = new Bucket(base, "Bundle", { removalPolicy: RemovalPolicy.DESTROY });
new CfnOutput(base, "BucketName", { value: bucket.bucketName });

if (process.env.EDGE_URLS_FILE) edgeStack(stack("edge"));
