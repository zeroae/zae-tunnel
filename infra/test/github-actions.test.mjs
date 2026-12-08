// Who may assume the role that GitHub Actions deploys with, and what it may do.
import assert from "node:assert/strict";
import { test } from "node:test";
import { App } from "aws-cdk-lib";
import { Template } from "aws-cdk-lib/assertions";
import { githubActions } from "../github-actions.ts";

let cachedTemplate;
function template() {
  if (cachedTemplate) return cachedTemplate;
  const app = new App();
  githubActions(app);
  const stack = app.node.tryFindChild("zae-tunnel-github-actions");
  assert.ok(stack, "there is no stack zae-tunnel-github-actions");
  assert.equal(stack.region, "us-east-1");
  cachedTemplate = Template.fromStack(stack).toJSON();
  return cachedTemplate;
}

const only = (resources, type) => {
  const found = Object.values(resources).filter(({ Type }) => Type === type);
  assert.equal(found.length, 1, `${found.length} of ${type}`);
  return found[0].Properties;
};

const arn = (...resource) => ({
  "Fn::Join": [
    "",
    [
      "arn:",
      { Ref: "AWS::Partition" },
      ":iam::",
      { Ref: "AWS::AccountId" },
      ...resource,
    ],
  ],
});

const ISSUER = "token.actions.githubusercontent.com";

/** IAM's StringEquals and StringLike, of the claims of GitHub's token. */
const operators = {
  StringEquals: (pattern, value) => pattern === value,
  StringLike: (pattern, value) =>
    new RegExp(
      `^${pattern
        .replace(/[.+^${}()|[\]\\]/g, "\\$&")
        .replaceAll("*", ".*")
        .replaceAll("?", ".")}$`,
      "s",
    ).test(value),
};

/** Whether the role's trust lets in a job whose token holds the claims. */
function lets(claims) {
  const { Statement } = only(
    template().Resources,
    "AWS::IAM::Role",
  ).AssumeRolePolicyDocument;
  return Statement.some(({ Effect, Action, Principal, Condition }) => {
    assert.equal(Effect, "Allow");
    assert.equal(Action, "sts:AssumeRoleWithWebIdentity");
    assert.deepEqual(Principal, {
      Federated: arn(`:oidc-provider/${ISSUER}`),
    });
    return Object.entries(Condition).every(([operator, conditions]) =>
      Object.entries(conditions).every(([key, patterns]) => {
        assert.ok(operators[operator], `the test knows no ${operator}`);
        assert.ok(key.startsWith(`${ISSUER}:`), key);
        const value = claims[key.slice(ISSUER.length + 1)];
        return [patterns]
          .flat()
          .some(
            (pattern) =>
              value !== undefined && operators[operator](pattern, value),
          );
      }),
    );
  });
}

const AUDIENCE = "sts.amazonaws.com";
// What GitHub gives this repository as the prefix of its subjects:
// gh api repos/zeroae/zae-tunnel/actions/oidc/customization/sub
const REPOSITORY = "repo:zeroae@11018406/zae-tunnel@1480117930";

// The workflow a job runs in, as GitHub names it in the token: measured on 2026-12-04,
// a job of an ordinary workflow holds its own file at its ref.
const WORKFLOWS = "zeroae/zae-tunnel/.github/workflows";
const DEPLOY = `${WORKFLOWS}/deploy-test.yml@refs/heads/main`;
const MAIN = `${REPOSITORY}:ref:refs/heads/main`;

test("the test deployment's deploy on main may assume the deploy role", () => {
  assert.ok(lets({ aud: AUDIENCE, sub: MAIN, job_workflow_ref: DEPLOY }));
});

// The release deploys the real deployment, and nothing else does (#91).
test("the release's workflow at its tag may assume the deploy role", () => {
  for (const tag of ["v0.1.0", "v1.1.0-rc.1"]) {
    assert.ok(
      lets({
        aud: AUDIENCE,
        sub: `${REPOSITORY}:ref:refs/tags/${tag}`,
        job_workflow_ref: `${WORKFLOWS}/release.yml@refs/tags/${tag}`,
      }),
      tag,
    );
  }
});

// Its jobs run what dependencies built, so it must reach no further than its own role.
for (const [what, sub, workflow] of [
  [
    "the examples' run on main",
    MAIN,
    `${WORKFLOWS}/examples.yml@refs/heads/main`,
  ],
  ["another workflow on main", MAIN, `${WORKFLOWS}/checks.yml@refs/heads/main`],
  ["a job with no workflow named", MAIN, undefined],
  [
    "the deploy's workflow file in another repository",
    MAIN,
    `zeroae/other/.github/workflows/deploy-test.yml@refs/heads/main`,
  ],
  [
    "the examples' run that a release calls",
    `${REPOSITORY}:ref:refs/tags/v0.1.0`,
    `${WORKFLOWS}/examples.yml@refs/tags/v0.1.0`,
  ],
  [
    "the test deployment's deploy at a release tag",
    `${REPOSITORY}:ref:refs/tags/v0.1.0`,
    `${WORKFLOWS}/deploy-test.yml@refs/tags/v0.1.0`,
  ],
  [
    "the release's workflow on main",
    MAIN,
    `${WORKFLOWS}/release.yml@refs/heads/main`,
  ],
  [
    "the release's workflow on a branch named as a release tag",
    `${REPOSITORY}:ref:refs/heads/v0.1.0`,
    `${WORKFLOWS}/release.yml@refs/heads/v0.1.0`,
  ],
  [
    "the release's workflow as main has it, at a tag",
    `${REPOSITORY}:ref:refs/tags/v0.1.0`,
    `${WORKFLOWS}/release.yml@refs/heads/main`,
  ],
  [
    "the release's workflow at a tag that is not a release's",
    `${REPOSITORY}:ref:refs/tags/x`,
    `${WORKFLOWS}/release.yml@refs/tags/x`,
  ],
  [
    "the test deployment's deploy as main has it, at a tag",
    `${REPOSITORY}:ref:refs/tags/v0.1.0`,
    DEPLOY,
  ],
  [
    "a workflow that the release calls",
    `${REPOSITORY}:ref:refs/tags/v0.1.0`,
    `${WORKFLOWS}/release-build.yml@refs/tags/v0.1.0`,
  ],
]) {
  test(`${what} may not assume the deploy role`, () => {
    assert.equal(
      lets({ aud: AUDIENCE, sub, job_workflow_ref: workflow }),
      false,
    );
  });
}

for (const [what, sub, aud = AUDIENCE] of [
  ["a pull request", `${REPOSITORY}:pull_request`],
  [
    "a pull request's job with an environment",
    `${REPOSITORY}:environment:main`,
  ],
  [
    "an environment named as main's ref",
    `${REPOSITORY}:environment:ref%3Arefs/heads/main`,
  ],
  ["a pull request's merge ref", `${REPOSITORY}:ref:refs/pull/1/merge`],
  ["a branch that begins with main", `${REPOSITORY}:ref:refs/heads/main-x`],
  ["a branch under main", `${REPOSITORY}:ref:refs/heads/main/x`],
  ["a branch that ends in main", `${REPOSITORY}:ref:refs/heads/x/main`],
  ["a branch named as a release tag", `${REPOSITORY}:ref:refs/heads/v0.1.0`],
  [
    "a branch that holds a tag's ref",
    `${REPOSITORY}:ref:refs/heads/refs/tags/v1`,
  ],
  ["a tag that is not a release's", `${REPOSITORY}:ref:refs/tags/x`],
  ["a tag named main", `${REPOSITORY}:ref:refs/tags/main`],
  ["a tag under another name", `${REPOSITORY}:ref:refs/tags/x/v0.1.0`],
  [
    "a repository whose name begins the same",
    "repo:zeroae@11018406/zae-tunnel-x@1480117931:ref:refs/heads/main",
  ],
  [
    "a repository whose id begins the same",
    "repo:zeroae@11018406/zae-tunnel@14801179301:ref:refs/heads/main",
  ],
  [
    "a repository of the same name, made after this one",
    "repo:zeroae@11018406/zae-tunnel@1480117931:ref:refs/heads/main",
  ],
  [
    "an owner of the same name, made after this one",
    "repo:zeroae@11018407/zae-tunnel@1480117930:ref:refs/heads/main",
  ],
  ["a subject with no ids", "repo:zeroae/zae-tunnel:ref:refs/heads/main"],
  [
    "a subject in another case",
    `${REPOSITORY}:ref:refs/heads/main`.toUpperCase(),
  ],
  ["no subject", undefined],
  [
    "a token for another audience",
    `${REPOSITORY}:ref:refs/heads/main`,
    "https://github.com/zeroae",
  ],
]) {
  test(`${what} may not assume the deploy role`, () => {
    assert.equal(lets({ aud, sub, job_workflow_ref: DEPLOY }), false, sub);
  });
}

test("the deploy role is named as the account requires, with its boundary, and may only deploy a CDK app", () => {
  const { Resources, Outputs } = template();
  const role = only(Resources, "AWS::IAM::Role");
  const policy = only(Resources, "AWS::IAM::ManagedPolicy");
  const [roleId] = Object.keys(Resources).filter(
    (id) => Resources[id].Type === "AWS::IAM::Role",
  );
  const [policyId] = Object.keys(Resources).filter(
    (id) => Resources[id].Type === "AWS::IAM::ManagedPolicy",
  );
  const name = "PowerUserPB-zae-tunnel-github-actions-deploy";

  assert.equal(Object.keys(Resources).length, 2);
  assert.equal(role.RoleName, name);
  assert.deepEqual(
    role.PermissionsBoundary,
    arn(":policy/ZAEPowerUserBoundary"),
  );
  assert.deepEqual(role.ManagedPolicyArns, [{ Ref: policyId }]);
  assert.equal(role.Policies, undefined);
  assert.equal(policy.ManagedPolicyName, name);
  // The two of the roles `cdk bootstrap` made that a deploy with no image and no
  // lookup assumes.
  const account = { Ref: "AWS::AccountId" };
  assert.deepEqual(policy.PolicyDocument.Statement, [
    {
      Effect: "Allow",
      Action: "sts:AssumeRole",
      Resource: ["deploy", "file-publishing"].map((bootstrap) =>
        arn(`:role/cdk-hnb659fds-${bootstrap}-role-`, account, "-us-east-1"),
      ),
    },
  ]);
  assert.deepEqual(Outputs.DeployRoleArn.Value, {
    "Fn::GetAtt": [roleId, "Arn"],
  });
});
