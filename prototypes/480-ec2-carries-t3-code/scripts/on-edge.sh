#!/usr/bin/env bash
# PROTOTYPE #480: runs a shell command on the machine through SSM Run Command. usage: on-edge.sh <command>
set -euo pipefail
H=$(cd "$(dirname "$0")/.." && pwd); . "$H/scripts/env.sh"; I=$(jq -r .InstanceId "$H/work/edge.json")
C=$(aws ssm send-command --instance-ids "$I" --document-name AWS-RunShellScript --parameters "$(jq -n --arg c "$1" '{commands:[$c]}')" --query Command.CommandId --output text)
sleep 2
aws ssm wait command-executed --command-id "$C" --instance-id "$I" 2>/dev/null || true
aws ssm get-command-invocation --command-id "$C" --instance-id "$I" --query '[StandardOutputContent,StandardErrorContent]' --output text
