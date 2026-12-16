// PROTOTYPE #479, throwaway: stacks zae-tunnel-proto-479-*, tagged zae-tunnel-prototype=479.
import { App, CfnOutput, RemovalPolicy, Stack, Tags } from "aws-cdk-lib";
import { front } from "./front.ts";
import { Broker, BrokerIssuer } from "@zeroae/zae-tunnel-cdk";
import { CfnUserPoolUser, type UserPool } from "aws-cdk-lib/aws-cognito";
import { ManagedPolicy } from "aws-cdk-lib/aws-iam";
import { PolicyStatement } from "aws-cdk-lib/aws-iam";
import { Bucket } from "aws-cdk-lib/aws-s3";
import { role } from "./common.ts";

export const app = new App();
export const stack = (id: string) => {
  const s = new Stack(app, `zae-tunnel-proto-479-${id}`, {
    env: { account: process.env.CDK_DEFAULT_ACCOUNT, region: "us-east-1" },
  });
  Tags.of(s).add("zae-tunnel-prototype", "479");
  return s;
};

// The bucket for MicroVM code artifacts, and the role Lambda assumes to build an image.
const base = stack("base");
const bucket = new Bucket(base, "Bundle", { removalPolicy: RemovalPolicy.DESTROY });
const build = role(base, "mvmbuild", "lambda.amazonaws.com");
build.addToPolicy(new PolicyStatement({ actions: ["s3:GetObject"], resources: [bucket.arnForObjects("*")] }));
build.addToPolicy(new PolicyStatement({ actions: ["logs:CreateLogGroup", "logs:CreateLogStream", "logs:PutLogEvents"], resources: ["*"] }));
new CfnOutput(base, "BucketName", { value: bucket.bucketName });
new CfnOutput(base, "MvmBuildRoleArn", { value: build.roleArn });

// The broker, with its own pool and one throwaway user, as #464 did.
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
  username: "proto479@example.invalid",
  userAttributes: [
    { name: "email", value: "proto479@example.invalid" },
    { name: "email_verified", value: "true" },
  ],
  messageAction: "SUPPRESS",
});
new CfnOutput(b, "BrokerUrl", { value: broker.url });
new CfnOutput(b, "UserPoolId", { value: pool.userPoolId });

if (process.env.PROTO_SECRET && process.env.IMAGE_ARN) front(stack("front"), process.env.PROTO_SECRET, process.env.IMAGE_ARN);
