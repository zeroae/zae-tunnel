#!/usr/bin/env bash
# Open a port-forwarding session to the box as the sandbox client role, with
# AWS's own client. usage: session.sh [local port, default 18080]
# Each session to a box outside EC2 is billed (about $0.05).
set -euo pipefail
cd "$(dirname "$0")"; . ./env.sh
LOCAL=${1:-18080}
ACCT=$(aws sts get-caller-identity --query Account --output text)
NODE=$(aws ssm describe-instance-information --filters "Key=tag:$TAG_KEY,Values=$TAG_VALUE" \
  --query 'InstanceInformationList[0].InstanceId' --output text)
read -r AK SK ST < <(aws sts assume-role --role-arn "arn:aws:iam::$ACCT:role/$CLIENT_ROLE" \
  --role-session-name zt-sandbox --query 'Credentials.[AccessKeyId,SecretAccessKey,SessionToken]' --output text)
unset AWS_PROFILE
export AWS_ACCESS_KEY_ID=$AK AWS_SECRET_ACCESS_KEY=$SK AWS_SESSION_TOKEN=$ST
exec aws ssm start-session --target "$NODE" --document-name AWS-StartPortForwardingSession \
  --parameters "portNumber=$APP_PORT,localPortNumber=$LOCAL"
