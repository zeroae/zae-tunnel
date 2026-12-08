// The same deployment, in an account that lets you create a role only with a name of a
// certain form and with a permissions boundary.
import { Broker } from "@zeroae/zae-tunnel-cdk";
import { App, Stack } from "aws-cdk-lib";
import { ManagedPolicy } from "aws-cdk-lib/aws-iam";

const app = new App();
const stack = new Stack(app, "zae-tunnel-home", {
  env: { region: "us-east-1" },
});
new Broker(stack, "home", {
  roleNameFormat: "PowerUserPB-{name}",
  policyNameFormat: "PowerUserPB-{name}",
  permissionsBoundary: ManagedPolicy.fromManagedPolicyName(
    stack,
    "Boundary",
    "MyBoundary",
  ),
});
