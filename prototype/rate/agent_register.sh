#!/bin/sh
# THROWAWAY. One-use hybrid activation (tag zae-tunnel=rate) and registration of our agent as a managed node. Code never printed.
set -eu
cd "$(dirname "$0")/agent"; mkdir -p state
export AWS_PROFILE=${AWS_PROFILE:-zeroae-code/ZAEPowerUserAccess} AWS_REGION=us-east-1
[ -f state/activation.json ] || aws ssm create-activation --iam-role PowerUserPB-zae-tunnel-sandbox-node --registration-limit 1 \
  --default-instance-name zae-tunnel-rate-agent --tags Key=zae-tunnel,Value=rate > state/activation.json
ID=$(python3 -I -c "import json;print(json.load(open('state/activation.json'))['ActivationId'])")
CODE=$(python3 -I -c "import json;print(json.load(open('state/activation.json'))['ActivationCode'])")
./target/release/own-agent register "$ID" "$CODE" 2>&1 | sed -e "s/$CODE/<code>/g"
