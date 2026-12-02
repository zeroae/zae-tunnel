#!/bin/sh
# usage: refusal.sh <label> <start-session args...>   e.g. refusal.sh otherport --document-name AWS-StartPortForwardingSession --parameters portNumber=19238,localPortNumber=19302
# Starts a session our agent should refuse, watches what the caller sees for 30 s, then terminates and shows the session record.
cd "$(dirname "$0")"; P="--profile zeroae-code/ZAEPowerUserAccess --region us-east-1"
ID=$(python3 -I -c "import json;print(json.load(open('state/registration.json'))['instance_id'])")
LABEL=$1; shift
echo "date: $(date -u +%FT%TZ)"
timeout 45 aws ssm start-session $P --target $ID "$@" < /dev/null > state/client.log 2>&1 &
CP=$!
sleep 6; SID=$(grep -o 'SessionId: [^ ]*' state/client.log | cut -d' ' -f2); echo "session id: $SID"
for t in 6 12 20; do sleep $( [ $t = 6 ] && echo 0 || echo $((t==12?6:8)) ); echo "--- t=$t s: client alive: $(kill -0 $CP 2>/dev/null && echo yes || echo no); status:"; [ -n "$SID" ] && aws ssm describe-sessions $P --state Active --filters key=SessionId,value=$SID --query 'Sessions[].[Status,DocumentName]' --output text; done
echo "--- history record"; [ -n "$SID" ] && aws ssm describe-sessions $P --state History --filters key=SessionId,value=$SID --query 'Sessions[].[Status,DocumentName,Reason,EndDate]' --output text
echo "--- client output so far"; cat state/client.log
[ -n "$SID" ] && aws ssm terminate-session $P --session-id $SID --query SessionId --output text | sed 's/^/terminated /'
kill $CP 2>/dev/null
sleep 2; echo "--- history record after terminate"; [ -n "$SID" ] && aws ssm describe-sessions $P --state History --filters key=SessionId,value=$SID --query 'Sessions[].[Status,DocumentName,Reason]' --output text
