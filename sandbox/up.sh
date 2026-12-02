#!/usr/bin/env bash
# Create the sandbox: two IAM roles, a hybrid activation, and the box (a
# container that registers as a managed node). Safe to run again: it creates
# only what is missing.
set -euo pipefail
cd "$(dirname "$0")"; . ./env.sh
ACCT=$(aws sts get-caller-identity --query Account --output text)

if ! aws iam get-role --role-name "$NODE_ROLE" >/dev/null 2>&1; then
  aws iam create-role --role-name "$NODE_ROLE" --permissions-boundary "$BOUNDARY" \
    --description "zae-tunnel sandbox: the role the box assumes as a managed node" \
    --tags Key=$TAG_KEY,Value=$TAG_VALUE \
    --assume-role-policy-document "$(sed "s/ACCT/$ACCT/g" node-trust.json)" >/dev/null
  aws iam attach-role-policy --role-name "$NODE_ROLE" --policy-arn arn:aws:iam::aws:policy/AmazonSSMManagedInstanceCore
  echo "created role $NODE_ROLE"
fi
if ! aws iam get-role --role-name "$CLIENT_ROLE" >/dev/null 2>&1; then
  aws iam create-role --role-name "$CLIENT_ROLE" --permissions-boundary "$BOUNDARY" \
    --description "zae-tunnel sandbox: may open a port-forwarding session to the sandbox box, nothing else" \
    --tags Key=$TAG_KEY,Value=$TAG_VALUE \
    --assume-role-policy-document "$(sed "s/ACCT/$ACCT/g" client-trust.json)" >/dev/null
  echo "created role $CLIENT_ROLE"
fi
aws iam put-role-policy --role-name "$CLIENT_ROLE" --policy-name port-forward-to-sandbox-box \
  --policy-document "$(sed "s/ACCT/$ACCT/g" client-policy.json)"

docker build -q -t "$IMAGE" . >/dev/null
if docker container inspect "$CONTAINER" >/dev/null 2>&1; then
  docker start "$CONTAINER" >/dev/null
else
  args=()
  if ! docker run --rm -v "$VOLUME:/v" --entrypoint test "$IMAGE" -s /v/registration; then
    # A new role is not always visible to SSM at once, so retry briefly.
    for _ in 1 2 3 4 5 6; do
      act=$(aws ssm create-activation --iam-role "$NODE_ROLE" --registration-limit 1 \
        --default-instance-name "$CONTAINER" --description "zae-tunnel sandbox box" \
        --tags Key=$TAG_KEY,Value=$TAG_VALUE --query '[ActivationId,ActivationCode]' --output text 2>/dev/null) && break
      act=""; sleep 5
    done
    [ -n "$act" ] || { echo "could not create an activation" >&2; exit 1; }
    args=(-e "SSM_ACTIVATION_ID=${act%%$'\t'*}" -e "SSM_ACTIVATION_CODE=${act##*$'\t'}")
    echo "created activation ${act%%$'\t'*} (one registration, expires in 24 hours)"
  fi
  # A fixed hostname and MAC keep the agent's hardware fingerprint stable.
  docker run -d --name "$CONTAINER" --hostname "$CONTAINER" --mac-address 02:5a:41:45:00:01 \
    --restart no -e AWS_REGION -v "$VOLUME:/var/lib/amazon/ssm" "${args[@]}" "$IMAGE" >/dev/null
fi
./status.sh
