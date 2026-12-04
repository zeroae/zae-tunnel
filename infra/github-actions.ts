import { type App, CfnOutput, DefaultStackSynthesizer } from "aws-cdk-lib";
import {
  ManagedPolicy,
  PolicyStatement,
  Role,
  WebIdentityPrincipal,
} from "aws-cdk-lib/aws-iam";
import { boundary, NAME_FORMAT, ourStack } from "./account.ts";

/** GitHub Actions' sign-in provider, which the account already holds. */
export const ISSUER = "token.actions.githubusercontent.com";

/**
 * How the subject of every token of this repository's begins. GitHub gives a
 * repository made since July 2026 a subject that holds its owner's id and its own,
 * so that a later owner or repository of the same name is another subject.
 */
export const REPOSITORY = "repo:zeroae@11018406/zae-tunnel@1480117930";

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
    // Only main and a release's tag. The subject of a pull request ends in
    // `:pull_request`, and that of a job with an environment in its name.
    assumedBy: new WebIdentityPrincipal(iam("oidc-provider", ISSUER), {
      StringEquals: { [`${ISSUER}:aud`]: "sts.amazonaws.com" },
      StringLike: {
        [`${ISSUER}:sub`]: [
          `${REPOSITORY}:ref:refs/heads/main`,
          `${REPOSITORY}:ref:refs/tags/v*`,
        ],
      },
    }),
  });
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
