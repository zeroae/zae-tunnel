// PROTOTYPE for issue #464, throwaway: stacks zae-tunnel-proto-464-*, tagged zae-tunnel-prototype=464.
import { Broker, BrokerIssuer } from "@zeroae/zae-tunnel-cdk";
import { App, CfnOutput, RemovalPolicy, Stack, Tags } from "aws-cdk-lib";
import { CfnUserPoolUser, type UserPool } from "aws-cdk-lib/aws-cognito";
import { Bucket } from "aws-cdk-lib/aws-s3";
import { ManagedPolicy } from "aws-cdk-lib/aws-iam";
import { ec2Stack } from "./ec2.ts";
import { fargateStack } from "./fargate.ts";
import { microvmStack } from "./microvm.ts";

const NAME_FORMAT = "PowerUserPB-{name}";
export const USER = "proto464@example.invalid";

const app = new App();
const stack = (id: string) => {
  const s = new Stack(app, `zae-tunnel-proto-464-${id}`, {
    env: { account: process.env.CDK_DEFAULT_ACCOUNT, region: "us-east-1" },
  });
  Tags.of(s).add("zae-tunnel-prototype", "464");
  return s;
};

// The broker, with its own pool and one throwaway user.
const b = stack("broker");
const broker = new Broker(b, "proto", {
  disposable: true,
  roleNameFormat: NAME_FORMAT,
  policyNameFormat: NAME_FORMAT,
  permissionsBoundary: ManagedPolicy.fromManagedPolicyName(b, "Boundary", "ZAEPowerUserBoundary"),
  issuer: BrokerIssuer.ownPool({}),
});
const pool = broker.node.findChild("UserPool") as UserPool;
new CfnUserPoolUser(b, "User", {
  userPoolId: pool.userPoolId,
  username: USER,
  userAttributes: [
    { name: "email", value: USER },
    { name: "email_verified", value: "true" },
  ],
  messageAction: "SUPPRESS",
});
new CfnOutput(b, "BrokerUrl", { value: broker.url });
new CfnOutput(b, "UserPoolId", { value: pool.userPoolId });

// A bucket for the edge bundle (binaries, a sign-in). Emptied by hand before removal.
const base = stack("base");
const bucket = new Bucket(base, "Bundle", { removalPolicy: RemovalPolicy.DESTROY });
new CfnOutput(base, "BucketName", { value: bucket.bucketName });

if (process.env.EDGE_URLS_FILE) ec2Stack(stack("ec2"));

// MicroVM image build role: Lambda assumes it to read the code artifact and write build logs.
import { PolicyStatement } from "aws-cdk-lib/aws-iam";
import { role as mkRole } from "./waker.ts";
const buildRole = mkRole(base, "mvmbuild", "lambda.amazonaws.com");
buildRole.addToPolicy(new PolicyStatement({ actions: ["s3:GetObject"], resources: [bucket.arnForObjects("*")] }));
buildRole.addToPolicy(new PolicyStatement({ actions: ["logs:CreateLogGroup", "logs:CreateLogStream", "logs:PutLogEvents"], resources: ["*"] }));
new CfnOutput(base, "MvmBuildRoleArn", { value: buildRole.roleArn });
if (process.env.EDGE_URLS_FILE) fargateStack(stack("fargate"));
if (process.env.EDGE_URLS_FILE) microvmStack(stack("microvm"));
