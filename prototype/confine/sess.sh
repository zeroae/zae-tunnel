#!/usr/bin/env bash
# sess.sh LABEL ROLE NODE DOC PARAMS LOCALPORT [CURL_PATH]
#   Opens ONE port-forwarding session with AWS's CLI + session-manager-plugin as ROLE ("sso" = the single sign-on role itself),
#   curls the forwarded local port, then ends the session (kill + terminate-session). DOC "-" = no --document-name.
#   Appends one line to out/sessions.log for the session budget.
cd "$(dirname "$0")"; . ./env.sh
LABEL=$1 ROLE=$2 NODE=$3 DOC=$4 PARAMS=$5 LOCAL=$6
if [ "$ROLE" != sso ]; then
  read -r AK SK ST < <(aws sts assume-role --role-arn "arn:aws:iam::$ACCT:role/$ROLE" --role-session-name zt-confine \
     --query 'Credentials.[AccessKeyId,SecretAccessKey,SessionToken]' --output text)
  CLIENT_ENV=(env -u AWS_PROFILE AWS_ACCESS_KEY_ID=$AK AWS_SECRET_ACCESS_KEY=$SK AWS_SESSION_TOKEN=$ST)
else CLIENT_ENV=(env); fi
args=(--target "$NODE"); [ "$DOC" != - ] && args+=(--document-name "$DOC"); [ -n "$PARAMS" ] && args+=(--parameters "$PARAMS")
f=$(mktemp); echo "$(date -u +%FT%TZ) $LABEL role=$ROLE doc=$DOC params=$PARAMS" >> out/sessions.log
setsid "${CLIENT_ENV[@]}" timeout 40 aws ssm start-session "${args[@]}" > "$f" 2>&1 < /dev/null &
PID=$!
sleep 8
P=$(grep -o "Port [0-9]* opened" "$f" | head -1 | awk '{print $2}'); P=${P:-$LOCAL}
echo "--- forwarded curl (127.0.0.1:$P):"; curl -s --max-time 6 "http://127.0.0.1:$P/${7:-}" ; echo " [curl rc=$?]"
SID=$(grep -o 'SessionId: [^ ]*' "$f" | head -1 | awk '{print $2}')
kill -- -$PID 2>/dev/null; sleep 1
[ -n "$SID" ] && aws ssm terminate-session --session-id "$SID" --query SessionId --output text | sed 's/^/terminated /'
echo "--- client output:"; cat "$f" | redact; rm -f "$f"
