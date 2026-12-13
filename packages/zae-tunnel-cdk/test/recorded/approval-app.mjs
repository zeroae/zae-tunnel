// The CDK app that record-approval.mjs deploys. Its stack, named by `-c stack=<name>`, holds
// a handle that costs and does nothing, and `-c roles=<n>` IAM roles: one more role is a
// change that broadens IAM as CDK's command line reads it, since it lets a service assume
// the role. A role here has no policy, so it can do nothing. Its name and its permissions
// boundary are the ones that an account which limits IAM may ask for, as ours does
// (`roleNameFormat` in src/broker.ts).
//
// It is deployed with the credentials it is run with and no asset, so the run uses nothing
// of CDK's bootstrap stack and leaves nothing in its bucket.
import {
  App,
  CfnWaitConditionHandle,
  LegacyStackSynthesizer,
  Stack,
} from "aws-cdk-lib";
import { CfnRole } from "aws-cdk-lib/aws-iam";

const app = new App({ analyticsReporting: false });
const name = app.node.getContext("stack");
const stack = new Stack(app, name, {
  env: { region: "us-east-1" },
  synthesizer: new LegacyStackSynthesizer(),
});
new CfnWaitConditionHandle(stack, "nothing");
for (let n = 1; n <= Number(app.node.getContext("roles")); n++) {
  new CfnRole(stack, `role${n}`, {
    roleName: `PowerUserPB-${name}-${n}`,
    permissionsBoundary: "arn:aws:iam::aws:policy/PowerUserAccess",
    assumeRolePolicyDocument: {
      Version: "2012-10-17",
      Statement: [
        {
          Effect: "Allow",
          Principal: { Service: "lambda.amazonaws.com" },
          Action: "sts:AssumeRole",
        },
      ],
    },
  });
}
