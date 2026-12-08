import {
  type App,
  CfnOutput,
  DefaultStackSynthesizer,
  Stack,
} from "aws-cdk-lib";
import {
  ManagedPolicy,
  PolicyStatement,
  Role,
  WebIdentityPrincipal,
} from "aws-cdk-lib/aws-iam";
import type { Construct } from "constructs";
import { boundary, NAME_FORMAT, ourStack } from "./account.ts";

/** GitHub Actions' sign-in provider, which the account already holds. */
export const ISSUER = "token.actions.githubusercontent.com";

/**
 * How the subject of every token of this repository's begins. GitHub gives a
 * repository made since July 2026 a subject that holds its owner's id and its own,
 * so that a later owner or repository of the same name is another subject.
 */
export const REPOSITORY = "repo:zeroae@11018406/zae-tunnel@1480117930";

/**
 * How a token names the workflow its job runs in, before `<file>@<ref>`. Measured on
 * 2026-12-04, with a throwaway workflow on a branch and two throwaway roles: a job of
 * an ordinary workflow holds its own file at its ref as `job_workflow_ref`, and STS let
 * in the role whose condition named that file and refused the one that named another.
 */
export const WORKFLOWS = "zeroae/zae-tunnel/.github/workflows";

/** The refs of a release's tags (.github/workflows/release.yml), as a pattern. */
export const RELEASES = "refs/tags/v*";

/**
 * GitHub Actions' token for a job of one workflow of ours at a ref, as `main`'s
 * `refs/heads/main` or the pattern {@link RELEASES}. A workflow that another calls,
 * as a release calls the examples', is named in `job_workflow_ref` at its caller's
 * ref, and its subject is its caller's.
 */
export function workflowPrincipal(
  scope: Construct,
  ref: string,
  workflow: string,
): WebIdentityPrincipal {
  const aud = { [`${ISSUER}:aud`]: "sts.amazonaws.com" };
  const claims = {
    [`${ISSUER}:sub`]: `${REPOSITORY}:ref:${ref}`,
    [`${ISSUER}:job_workflow_ref`]: `${WORKFLOWS}/${workflow}@${ref}`,
  };
  return new WebIdentityPrincipal(
    Stack.of(scope).formatArn({
      service: "iam",
      region: "",
      resource: "oidc-provider",
      resourceName: ISSUER,
    }),
    ref.includes("*")
      ? { StringEquals: aud, StringLike: claims }
      : { StringEquals: { ...aud, ...claims } },
  );
}

/** Lets one more workflow's job at a ref assume a role, as {@link run} says. */
export function alsoAssumedBy(role: Role, principal: WebIdentityPrincipal) {
  role.assumeRolePolicy?.addStatements(
    new PolicyStatement({
      actions: [principal.assumeRoleAction],
      principals: [principal],
    }),
  );
}

/** What GitHub Actions needs in our account. It is deployed by hand. */
export function githubActions(app: App): void {
  const stack = ourStack(app, "github-actions");
  const iam = (resource: string, resourceName: string) =>
    stack.formatArn({
      service: "iam",
      region: "",
      resource,
      resourceName,
    });
  const name = NAME_FORMAT.replace(
    "{name}",
    "zae-tunnel-github-actions-deploy",
  );
  const role = new Role(stack, "Deploy", {
    roleName: name,
    permissionsBoundary: boundary(stack),
    // Only the test deployment's deploy on main. The subject of a pull request ends in
    // `:pull_request`, and that of a job with an environment in its name. Another
    // workflow on main, as the examples' run, runs what dependencies built.
    assumedBy: workflowPrincipal(stack, "refs/heads/main", "deploy-test.yml"),
  });
  // And the release's own workflow at its tag, whose deploys of the test deployment and
  // of the real one run nothing they built (.github/workflows/release.yml). A workflow
  // it calls is named by its own file, and is not let in.
  alsoAssumedBy(role, workflowPrincipal(stack, RELEASES, "release.yml"));
  // What a deploy with no image and no lookup assumes of the roles `cdk bootstrap`
  // made. It is all a deploy needs, and through them it may change any stack.
  const qualifier = DefaultStackSynthesizer.DEFAULT_QUALIFIER;
  role.addManagedPolicy(
    new ManagedPolicy(stack, "DeployPolicy", {
      managedPolicyName: name,
      statements: [
        new PolicyStatement({
          actions: ["sts:AssumeRole"],
          resources: ["deploy", "file-publishing"].map((bootstrap) =>
            iam(
              "role",
              `cdk-${qualifier}-${bootstrap}-role-${stack.account}-${stack.region}`,
            ),
          ),
        }),
      ],
    }),
  );
  new CfnOutput(stack, "DeployRoleArn", { value: role.roleArn });
}
