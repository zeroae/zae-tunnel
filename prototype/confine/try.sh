#!/usr/bin/env bash
# try.sh LABEL ROLE NODE DOC PARAMS [STDIN]
#   One StartSession attempt as ROLE ("sso" or a role name). DOC "-" = no --document-name. Output redacted.
#   If the API allows it a real session is opened (billed): it gets STDIN piped in (default none), is given 12 s, then
#   ended (kill + terminate-session of that id only). Appends to out/sessions.log only when a session was opened.
cd "$(dirname "$0")"; . ./env.sh
LABEL=$1 ROLE=$2 NODE=$3 DOC=$4 PARAMS=$5 IN=${6:-}
if [ "$ROLE" != sso ]; then
  read -r AK SK ST < <(aws sts assume-role --role-arn "arn:aws:iam::$ACCT:role/$ROLE" --role-session-name zt-confine \
     --query 'Credentials.[AccessKeyId,SecretAccessKey,SessionToken]' --output text)
  CE=(env -u AWS_PROFILE AWS_ACCESS_KEY_ID=$AK AWS_SECRET_ACCESS_KEY=$SK AWS_SESSION_TOKEN=$ST)
else CE=(env); fi
args=(--target "$NODE"); [ "$DOC" != - ] && args+=(--document-name "$DOC"); [ -n "$PARAMS" ] && args+=(--parameters "$PARAMS")
f=$(mktemp)
( sleep 4; printf "%b" "$IN"; sleep 10 ) | setsid "${CE[@]}" timeout 20 aws ssm start-session "${args[@]}" > "$f" 2>&1 &
PID=$!
sleep 19
SID=$(grep -o 'SessionId: [^ ]*' "$f" | head -1 | awk '{print $2}')
if [ -n "$SID" ]; then echo "$(date -u +%FT%TZ) $LABEL role=$ROLE doc=$DOC params=$PARAMS" >> out/sessions.log
  aws ssm terminate-session --session-id "$SID" --query SessionId --output text 2>&1 | sed 's/^/terminated /' | redact; fi
echo "RESULT[$LABEL role=$ROLE doc=$DOC]: $( [ -n "$SID" ] && echo 'SESSION OPENED' || echo 'no session' )"
sed 's/\x1b\[[0-9;?]*[a-zA-Z]//g' "$f" | tr -d '\r' | redact | head -25; rm -f "$f"
