#!/bin/sh
# Step 1: register with a one-use activation (creates the activation; code never printed)
cd "$(dirname "$0")"; P="--profile zeroae-code/ZAEPowerUserAccess --region us-east-1"
[ -f state/activation.json ] || aws ssm create-activation $P --iam-role PowerUserPB-zae-tunnel-sandbox-node --registration-limit 1 --default-instance-name zae-tunnel-ownagent --tags Key=zae-tunnel,Value=ownagent > state/activation.json
ID=$(python3 -I -c "import json;print(json.load(open('state/activation.json'))['ActivationId'])")
CODE=$(python3 -I -c "import json;print(json.load(open('state/activation.json'))['ActivationCode'])")
nice -n 19 cargo run -q -- register "$ID" "$CODE" 2>&1 | sed -e "s/$ID/<activation-id>/g" -e "s/$CODE/<code>/g" | ./redact.sh
