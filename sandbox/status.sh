#!/usr/bin/env bash
# Print the box's managed-node id and whether SSM sees it online.
set -euo pipefail
cd "$(dirname "$0")"; . ./env.sh
for _ in $(seq 1 20); do
  out=$(aws ssm describe-instance-information --filters "Key=tag:$TAG_KEY,Values=$TAG_VALUE" \
    --query 'InstanceInformationList[].[InstanceId,PingStatus,AgentVersion,PlatformName]' --output text)
  case "$out" in *Online*) break;; esac
  sleep 3
done
echo "${out:-no managed node tagged $TAG_KEY=$TAG_VALUE yet}"
