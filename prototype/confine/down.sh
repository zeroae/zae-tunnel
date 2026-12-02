#!/usr/bin/env bash
# Remove everything the confine tests created. Matches ONLY names starting zae-tunnel-confine / PowerUserPB-zae-tunnel-confine
# and nodes tagged zae-tunnel=confine. Never touches the sandbox box, its volume, its node or its roles.
set -uo pipefail
cd "$(dirname "$0")"; . ./env.sh
echo "== containers"; for c in $(docker ps -a --format '{{.Names}}' | grep '^zae-tunnel-confine-'); do docker rm -f "$c" >/dev/null && echo "removed $c"; done
echo "== volumes";    for v in $(docker volume ls -q | grep '^zae-tunnel-confine-'); do docker volume rm "$v" >/dev/null && echo "removed $v"; done
echo "== image";      docker rmi "$IMAGE" >/dev/null 2>&1 && echo "removed image $IMAGE"
echo "== nodes tagged $TAG_KEY=$TAG_VALUE"
for id in $(aws ssm describe-instance-information --filters "Key=tag:$TAG_KEY,Values=$TAG_VALUE" --query 'InstanceInformationList[].InstanceId' --output text); do
  aws ssm deregister-managed-instance --instance-id "$id" && echo "deregistered $id"; done
echo "== activations"
for id in $(aws ssm describe-activations --query "ActivationList[?starts_with(DefaultInstanceName,'zae-tunnel-confine-')].ActivationId" --output text); do
  aws ssm delete-activation --activation-id "$id" && echo "deleted activation $id"; done
echo "== associations"
for id in $(aws ssm list-associations --query "Associations[?starts_with(AssociationName,'zae-tunnel-confine-')].AssociationId" --output text); do
  aws ssm delete-association --association-id "$id" && echo "deleted association $id"; done
echo "== documents"
for d in $(aws ssm list-documents --filters Key=Owner,Values=Self --query "DocumentIdentifiers[?starts_with(Name,'zae-tunnel-confine-')].Name" --output text); do
  aws ssm delete-document --name "$d" && echo "deleted document $d"; done
echo "== roles"
for r in $(aws iam list-roles --query "Roles[?starts_with(RoleName,'PowerUserPB-zae-tunnel-confine-')].RoleName" --output text); do
  for p in $(aws iam list-role-policies --role-name "$r" --query PolicyNames --output text); do aws iam delete-role-policy --role-name "$r" --policy-name "$p"; done
  for a in $(aws iam list-attached-role-policies --role-name "$r" --query 'AttachedPolicies[].PolicyArn' --output text); do aws iam detach-role-policy --role-name "$r" --policy-arn "$a"; done
  aws iam delete-role --role-name "$r" && echo "deleted role $r"; done
for p in $(aws iam list-policies --scope Local --query "Policies[?starts_with(PolicyName,'PowerUserPB-zae-tunnel-confine-')].Arn" --output text); do
  aws iam delete-policy --policy-arn "$p" && echo "deleted policy $p"; done
echo "== kms"
K=$(aws kms describe-key --key-id "$KMS_ALIAS" --query KeyMetadata.KeyId --output text 2>/dev/null)
if [ -n "${K:-}" ] && [ "$K" != None ]; then
  aws kms delete-alias --alias-name "$KMS_ALIAS" && echo "deleted alias $KMS_ALIAS"
  aws kms schedule-key-deletion --key-id "$K" --pending-window-in-days 7 --query '[KeyState,DeletionDate]' --output text && echo "key deletion scheduled"
fi
