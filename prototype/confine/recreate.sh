#!/usr/bin/env bash
# recreate.sh NAME RUNAS HOSTNAME MAC [IMAGEENV...] : remove container zae-tunnel-confine-NAME and start a new one on the SAME three volumes
#   RUNAS root|user ; no activation (the registration is in the volume). Prints the registered node id and what the agent logged.
set -uo pipefail
cd "$(dirname "$0")"; . ./env.sh
N=zae-tunnel-confine-$1 RUNAS=$2 HN=$3 MAC=$4
UIDARG=0; [ "$RUNAS" = user ] && UIDARG=1500
docker rm -f "$N" >/dev/null
docker run -d --name "$N" --hostname "$HN" --mac-address "$MAC" --restart no --user "$UIDARG" -e AWS_REGION -e ENFORCE_ROOT_OWNERSHIP=false -e APP_PORTS=8080 \
  -v "$N-state:/var/lib/amazon/ssm" -v "$N-etc:/etc/amazon/ssm" -v "$N-log:/var/log/amazon/ssm" "$IMAGE" >/dev/null
sleep 45
echo "registration file: $(docker exec $N sh -c 'cat /var/lib/amazon/ssm/registration' 2>&1 | tr -d '\n')"
docker logs "$N" 2>&1 | grep -E 'identity|fingerprint|Fingerprint|ERROR|Registration|registered|mismatch' | grep -v 'product_uuid\|seelog' | redact | cut -c1-260 | sort -u | head -12
aws ssm describe-instance-information --filters "Key=tag:zae-tunnel,Values=confine" --query "InstanceInformationList[?Name=='$N'].[InstanceId,PingStatus,IPAddress,ComputerName]" --output text | redact
aws ssm describe-instance-information --filters "Key=tag:zae-tunnel,Values=confine" --query 'length(InstanceInformationList)'
