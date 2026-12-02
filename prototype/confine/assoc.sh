#!/usr/bin/env bash
# assoc.sh NODE CONTAINER : State Manager association (AWS-RunShellScript) aimed at ONE confine node; wait 45 s; show status and the file it wrote; delete it.
cd "$(dirname "$0")"; . ./env.sh
NODE=$1; C=$2
AID=$(aws ssm create-association --name AWS-RunShellScript --association-name "zae-tunnel-confine-assoc-$C" \
  --targets "Key=InstanceIds,Values=$NODE" --parameters 'commands=["echo ASSOC-RAN as uid=$(id -u) $(whoami) at $(date -u +%T) > /tmp/assoc-ran.txt"]' \
  --query AssociationDescription.AssociationId --output text) || exit 1
echo "association $AID"
sleep 45
aws ssm describe-association --association-id "$AID" --query 'AssociationDescription.[Status.Name,Overview.Status,Overview.DetailedStatus,LastExecutionDate]' --output text | redact
echo "file on the box:"; docker exec zae-tunnel-confine-$C cat /tmp/assoc-ran.txt 2>&1
docker exec zae-tunnel-confine-$C rm -f /tmp/assoc-ran.txt
aws ssm delete-association --association-id "$AID" && echo "deleted association"
