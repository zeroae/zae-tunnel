#!/usr/bin/env bash
# Writes .creds.json with client-role temporary credentials (never committed).
set -euo pipefail
cd "$(dirname "$0")"
export AWS_PROFILE=zeroae-code/ZAEPowerUserAccess AWS_REGION=us-east-1
ACCT=$(aws sts get-caller-identity --query Account --output text)
aws sts assume-role --role-arn "arn:aws:iam::$ACCT:role/PowerUserPB-zae-tunnel-sandbox-client" --role-session-name zt-sandbox --duration-seconds 3600 \
 --query 'Credentials.{accessKeyId:AccessKeyId,secretAccessKey:SecretAccessKey,sessionToken:SessionToken}' --output json > .creds.json
python3 - <<PY
import json;d=json.load(open('.creds.json'));d['node']='$(aws ssm describe-instance-information --filters "Key=tag:zae-tunnel,Values=sandbox" --query 'InstanceInformationList[0].InstanceId' --output text)';d['region']='us-east-1'
json.dump(d,open('.creds.json','w'))
PY
chmod 600 .creds.json
