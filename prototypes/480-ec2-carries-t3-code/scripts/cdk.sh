#!/usr/bin/env bash
# PROTOTYPE #480: cdk in the prototype's app. usage: cdk.sh <cdk args>
set -euo pipefail
H=$(cd "$(dirname "$0")/.." && pwd); . "$H/scripts/env.sh"
export CDK_DEFAULT_ACCOUNT=$(aws sts get-caller-identity --query Account --output text) CDK_DEFAULT_REGION=us-east-1
cd "$H/cdk" && "$H/../../infra/node_modules/.bin/cdk" "$@"
