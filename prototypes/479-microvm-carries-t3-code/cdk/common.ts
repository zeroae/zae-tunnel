import { Stack } from "aws-cdk-lib";
import { ManagedPolicy, Role, ServicePrincipal } from "aws-cdk-lib/aws-iam";
import type { Construct } from "constructs";

export function role(scope: Construct, id: string, principal: string): Role {
  return new Role(scope, `Role${id}`, {
    roleName: `PowerUserPB-${Stack.of(scope).stackName}-${id}`,
    assumedBy: new ServicePrincipal(principal),
    permissionsBoundary: ManagedPolicy.fromManagedPolicyName(scope, `Boundary${id}`, "ZAEPowerUserBoundary"),
  });
}
