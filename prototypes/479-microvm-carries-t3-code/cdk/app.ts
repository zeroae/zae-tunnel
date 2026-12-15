// PROTOTYPE #479, throwaway: stacks zae-tunnel-proto-479-*, tagged zae-tunnel-prototype=479.
import { App, CfnOutput, RemovalPolicy, Stack, Tags } from "aws-cdk-lib";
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
