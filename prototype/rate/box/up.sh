#!/usr/bin/env bash
# THROWAWAY. Create the rate box: image, volume, one-use activation, container (AWS's agent + bulk app on the box's 127.0.0.1:9000).
# Adapted from sandbox/up.sh; touches no IAM. Names and tag are fixed: zae-tunnel-rate-box, tag zae-tunnel=rate.
set -euo pipefail
cd "$(dirname "$0")"
export AWS_PROFILE=${AWS_PROFILE:-zeroae-code/ZAEPowerUserAccess} AWS_REGION=us-east-1 AWS_DEFAULT_REGION=us-east-1
NODE_ROLE=PowerUserPB-zae-tunnel-sandbox-node; C=zae-tunnel-rate-box; V=zae-tunnel-rate-ssm
docker build -q -t $C . >/dev/null
act=$(aws ssm create-activation --iam-role "$NODE_ROLE" --registration-limit 1 --default-instance-name $C \
  --description "zae-tunnel rate box" --tags Key=zae-tunnel,Value=rate --query '[ActivationId,ActivationCode]' --output text)
docker run -d --name $C --hostname $C --mac-address 02:5a:41:45:00:02 --restart no -e AWS_REGION \
  -e "SSM_ACTIVATION_ID=${act%%$'\t'*}" -e "SSM_ACTIVATION_CODE=${act##*$'\t'}" -v "$V:/var/lib/amazon/ssm" $C >/dev/null
echo "created activation ${act%%$'\t'*}"
