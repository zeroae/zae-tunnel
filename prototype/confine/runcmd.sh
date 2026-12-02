#!/usr/bin/env bash
# runcmd.sh NODE SCRIPTFILE|'inline script' : Run Command (AWS-RunShellScript) to ONE node; wait 20 s; show status/output; cancel if still pending.
cd "$(dirname "$0")"; . ./env.sh
NODE=$1; SCRIPT=$2; [ -f "$SCRIPT" ] && SCRIPT=$(cat "$SCRIPT")
CID=$(aws ssm send-command --instance-ids "$NODE" --document-name AWS-RunShellScript --timeout-seconds 30 \
  --parameters "$(python3 -c 'import json,sys;print(json.dumps({"commands":[sys.argv[1]]}))' "$SCRIPT")" --query Command.CommandId --output text) || exit 1
echo "command $CID"
sleep 20
aws ssm get-command-invocation --command-id "$CID" --instance-id "$NODE" --query 'StandardOutputContent' --output text | redact
echo "[status: $(aws ssm get-command-invocation --command-id "$CID" --instance-id "$NODE" --query '[Status,StatusDetails,StandardErrorContent]' --output text | redact)]"
st=$(aws ssm get-command-invocation --command-id "$CID" --instance-id "$NODE" --query Status --output text)
case "$st" in Pending|InProgress|Delayed) aws ssm cancel-command --command-id "$CID" >/dev/null && echo "(cancelled $CID)";; esac
