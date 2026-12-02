#!/bin/sh
# THROWAWAY. One-use hybrid activation (tag zae-tunnel=bulk) and registration of the box side as a managed node. The code is never printed.
set -eu
cd "$(dirname "$0")"; mkdir -p state
export AWS_PROFILE=${AWS_PROFILE:-zeroae-code/ZAEPowerUserAccess} AWS_REGION=us-east-1 AWS_PAGER=
[ -f state/activation.json ] || aws ssm create-activation --iam-role PowerUserPB-zae-tunnel-bulk-node --registration-limit 1 \
  --default-instance-name zae-tunnel-bulk --tags Key=zae-tunnel,Value=bulk > state/activation.json
ID=$(python3 -I -c "import json;print(json.load(open('state/activation.json'))['ActivationId'])")
CODE=$(python3 -I -c "import json;print(json.load(open('state/activation.json'))['ActivationCode'])")
./target/release/box register "$ID" "$CODE" 2>&1 | CODE="$CODE" python3 -I -c "import os,sys;[print(l.replace(os.environ['CODE'],'<code>'),end='') for l in sys.stdin]"
