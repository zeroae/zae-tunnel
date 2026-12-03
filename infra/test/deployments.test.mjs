// What our own deployments' templates hold.
import assert from "node:assert/strict";
import { test } from "node:test";
import { App } from "aws-cdk-lib";
import { Template } from "aws-cdk-lib/assertions";
import { deployments } from "../deployments.ts";

function template(name) {
  const app = new App();
  deployments(app);
  const stack = app.node.tryFindChild(name);
  assert.ok(stack, `there is no stack ${name}`);
  assert.equal(stack.region, "us-east-1");
  return Template.fromStack(stack).toJSON();
}

test("the test deployment's roles and policies are named as the account requires, with its boundary", () => {
  const resources = Object.values(template("zae-tunnel-test").Resources);
  const properties = (type) =>
    resources
      .filter(({ Type }) => Type === type)
      .map(({ Properties }) => Properties);

  assert.deepEqual(
    properties("AWS::IAM::Role").map(({ RoleName, PermissionsBoundary }) => [
      RoleName,
      JSON.stringify(PermissionsBoundary),
    ]),
    ["node", "broker"].map((role) => [
      `PowerUserPB-zae-tunnel-test-${role}-us-east-1`,
      '{"Fn::Join":["",["arn:",{"Ref":"AWS::Partition"},":iam::",{"Ref":"AWS::AccountId"},":policy/ZAEPowerUserBoundary"]]}',
    ]),
  );
  assert.deepEqual(
    properties("AWS::IAM::ManagedPolicy").map(
      ({ ManagedPolicyName }) => ManagedPolicyName,
    ),
    ["node", "broker"].map(
      (policy) => `PowerUserPB-zae-tunnel-test-${policy}-us-east-1`,
    ),
  );
  for (const { Type } of resources) {
    assert.ok(
      !Type.startsWith("AWS::IAM::") ||
        ["AWS::IAM::Role", "AWS::IAM::ManagedPolicy"].includes(Type),
      Type,
    );
  }
});

test("deploying prints the test deployment's broker URL", () => {
  const { Outputs } = template("zae-tunnel-test");

  assert.equal(Outputs.BrokerUrl.Value["Fn::GetAtt"]?.[1], "ApiEndpoint");
});
