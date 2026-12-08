# `cdk bootstrap` in an account bootstrapped already, where IAM is limited, measured

"Your first tunnel" (`docs/try.md`, step 1) asks whether CDK's stack `CDKToolkit` is there before it runs `cdk bootstrap`, and says how to finish a refused update's rollback. This note is what it rests on.

A release reads when the test deployment's stack last changed through CDK's deploy role (`infra/stack-updated.sh`), which fact 3 rests on.

## 1. `cdk bootstrap` updates an existing `CDKToolkit` to the version its CDK knows

AWS's [bootstrapping page](https://docs.aws.amazon.com/cdk/v2/guide/bootstrapping-env.html) says that bootstrapping an environment again upgrades its stack. It does not say that the upgrade changes the stack's IAM roles, nor what becomes of the stack when IAM refuses the change.

**Measured.** On 2026-12-07, following "Your first tunnel" in `zeroae-code`, us-east-1, with the SSO permission set `ZAEPowerUserAccess`, which may not call `iam:PutRolePolicy` on CDK's roles. `CDKToolkit` was there, made on 2026-01-27 at version 30 (`/cdk-bootstrap/hnb659fds/version`). `npx cdk bootstrap` with CDK's command line 2.1149.0 started an update of `CDKToolkit` at 03:15:16Z. The stack's events: `CdkBootstrapVersion` `UPDATE_COMPLETE` (the parameter read 34), then `DeploymentActionRole` `UPDATE_FAILED`, "not authorized to perform: iam:PutRolePolicy on resource: role cdk-hnb659fds-deploy-role-…", then `UPDATE_ROLLBACK_IN_PROGRESS`, the rollback's own `iam:PutRolePolicy` refused the same way, and `UPDATE_ROLLBACK_FAILED` at 03:15:29Z. `cdk bootstrap` exited with the 403 AccessDenied.

## 2. A stack left `UPDATE_ROLLBACK_FAILED` this way still deploys, and a rollback that skips the role finishes it

**Measured.** The same day, right after: `npx cdk deploy zae-tunnel-try` published its assets and deployed in 97 s with `CDKToolkit` `UPDATE_ROLLBACK_FAILED`. Then, with the owner's leave, `aws cloudformation continue-update-rollback --region us-east-1 --stack-name CDKToolkit --resources-to-skip DeploymentActionRole` at 03:21:53Z: `UPDATE_ROLLBACK_COMPLETE` at 03:21:56Z, and the version parameter's history reads 30, 34, then 30 again, at 03:15:20Z and 03:15:27Z. The role was never changed, since both its updates were refused, so skipping it leaves it as it was.

## 3. The deploy role that `cdk bootstrap` made reads a stack's last change

AWS's [bootstrapping page](https://docs.aws.amazon.com/cdk/v2/guide/bootstrapping-env.html) says what the deploy role is for, not what it may read. CDK's bootstrap template, in the command line's package that `pnpm-lock.yaml` pins (`aws-cdk` 2.1149.0, `lib/api/bootstrap/bootstrap-template.yaml`), gives it AWS's managed policy `AWSCloudFormationReadOnlyAccess`.

**Measured.** On 2026-12-08, from 08:09:39Z to 08:09:44Z, in `zeroae-code`, us-east-1, with the SSO permission set `AWSPowerUserAccess`, where `CDKToolkit` was at version 30 (`/cdk-bootstrap/hnb659fds/version`, fact 1): `AWS_REGION=us-east-1 infra/stack-updated.sh zae-tunnel-test` assumed `cdk-hnb659fds-deploy-role-…-us-east-1`, exited 0 and printed `2026-12-08T06:27:31.652000+00:00`, the `LastUpdatedTime` that `aws cloudformation describe-stacks --stack-name zae-tunnel-test` answered under the person's own credentials.

**Relied on by** a release's check, before its real deploy, that the test deployment did not change while its examples ran (`.github/workflows/release.yml`, the jobs `test-deployment` and `deploy`).

## Not measured

- Whether a `cdk bootstrap` of the same version as the stack's changes nothing in such an account.
- `infra/stack-updated.sh` signed in as GitHub Actions' deploy role, whose policy lets it assume CDK's deploy role (`infra/github-actions.ts`), rather than as a person: a release's first run measures it.
