import { type App, Stack } from "aws-cdk-lib";
import { type IManagedPolicy, ManagedPolicy } from "aws-cdk-lib/aws-iam";
import type { Construct } from "constructs";

/** What our account requires of the name of a role and of a policy. */
export const NAME_FORMAT = "PowerUserPB-{name}";

/** What our account requires as the boundary of a role. */
export function boundary(scope: Construct): IManagedPolicy {
  return ManagedPolicy.fromManagedPolicyName(
    scope,
    "Boundary",
    "ZAEPowerUserBoundary",
  );
}

/** A stack of our own. */
export function ourStack(app: App, id: string): Stack {
  return new Stack(app, `zae-tunnel-${id}`, {
    // The account is whichever one the CDK CLI is signed in to.
    env: { account: process.env.CDK_DEFAULT_ACCOUNT, region: "us-east-1" },
  });
}
