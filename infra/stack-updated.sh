#!/usr/bin/env bash
# Prints when a stack of ours was last changed, as CloudFormation tells it, for a release
# to find whether the test deployment changed while its examples ran (#248;
# .github/workflows/release.yml):
#
#   infra/stack-updated.sh <stack>
#
# Signed in as GitHub Actions' deploy role, which may only assume the roles that
# `cdk bootstrap` made, with the default qualifier (infra/github-actions.ts). It reads
# the stack as CDK's deploy role, which may (docs/research/
# 2026-12-07-cdk-bootstrap-in-an-account-that-limits-iam.md, fact 3). AWS_REGION is the
# one configure-aws-credentials sets.
set -euo pipefail
stack="${1:?usage: stack-updated.sh <stack>}"
region="${AWS_REGION:?AWS_REGION is not set}"

account="$(aws sts get-caller-identity --query Account --output text)"
role="arn:aws:iam::${account}:role/cdk-hnb659fds-deploy-role-${account}-${region}"
credentials="$(aws sts assume-role --role-arn "$role" \
  --role-session-name zae-tunnel-release --duration-seconds 900 \
  --query 'Credentials.[AccessKeyId,SecretAccessKey,SessionToken]' --output text)"
read -r key secret token <<<"$credentials"
# A stack never updated since it was made has no LastUpdatedTime.
AWS_ACCESS_KEY_ID="$key" AWS_SECRET_ACCESS_KEY="$secret" AWS_SESSION_TOKEN="$token" \
  aws cloudformation describe-stacks --stack-name "$stack" --region "$region" \
  --query 'Stacks[0].LastUpdatedTime || Stacks[0].CreationTime' --output text
