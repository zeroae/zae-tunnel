#!/bin/sh
# usage: client.sh <local-port> <remote-port> [document] ; starts an AWS-CLI port session to our node, curls it, ends it.
cd "$(dirname "$0")"; P="--profile zeroae-code/ZAEPowerUserAccess --region us-east-1"
ID=$(python3 -I -c "import json;print(json.load(open('state/registration.json'))['instance_id'])")
DOC=${3:-AWS-StartPortForwardingSession}
echo "date: $(date -u +%FT%TZ)"
timeout 60 aws ssm start-session $P --target $ID --document-name $DOC --parameters portNumber=$2,localPortNumber=$1 > state/client.log 2>&1 &
CP=$!
sleep 12
echo "--- curl http://127.0.0.1:$1/"; timeout 15 curl -sS -m 10 -i http://127.0.0.1:$1/ 2>&1 | head -20
echo "--- curl again (second connection)"; timeout 15 curl -sS -m 10 http://127.0.0.1:$1/ 2>&1 | head -3
kill $CP 2>/dev/null; sleep 1
SID=$(grep -o 'SessionId: [^ ]*' state/client.log | cut -d' ' -f2); [ -n "$SID" ] && aws ssm terminate-session $P --session-id $SID --query SessionId --output text | sed 's/^/terminated /'
echo "--- client output"; cat state/client.log
echo "--- sessions still active for the node"
aws ssm describe-sessions $P --state Active --filters key=Target,value=$ID --query 'Sessions[].[SessionId,Status,DocumentName]' --output text
