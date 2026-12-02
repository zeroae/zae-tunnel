#!/usr/bin/env bash
# Tear the sandbox down: the box, its registration, the activation and both roles.
set -uo pipefail
cd "$(dirname "$0")"; . ./env.sh
docker rm -f "$CONTAINER" >/dev/null 2>&1 && echo "removed container"
docker volume rm "$VOLUME" >/dev/null 2>&1 && echo "removed volume"
for id in $(aws ssm describe-instance-information --filters "Key=tag:$TAG_KEY,Values=$TAG_VALUE" \
    --query 'InstanceInformationList[].InstanceId' --output text); do
  aws ssm deregister-managed-instance --instance-id "$id" && echo "deregistered $id"
done
for id in $(aws ssm describe-activations --query "ActivationList[?DefaultInstanceName=='$CONTAINER'].ActivationId" --output text); do
  aws ssm delete-activation --activation-id "$id" && echo "deleted activation $id"
done
aws iam delete-role-policy --role-name "$CLIENT_ROLE" --policy-name port-forward-to-sandbox-box 2>/dev/null
aws iam delete-role --role-name "$CLIENT_ROLE" 2>/dev/null && echo "deleted role $CLIENT_ROLE"
aws iam detach-role-policy --role-name "$NODE_ROLE" --policy-arn arn:aws:iam::aws:policy/AmazonSSMManagedInstanceCore 2>/dev/null
aws iam delete-role --role-name "$NODE_ROLE" 2>/dev/null && echo "deleted role $NODE_ROLE"
