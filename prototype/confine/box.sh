#!/usr/bin/env bash
# box.sh NAME RUNAS ENFORCE NODEROLE PREP MACSUFFIX [APP_PORTS]
#   NAME      container name suffix: zae-tunnel-confine-NAME (volumes -state/-etc/-log)
#   RUNAS     root | user   (user = uid 1500 "agentuser", no sudo, no extra groups)
#   ENFORCE   unset | false (writes Agent.EnforceWorkspaceRootOwnership=false)
#   NODEROLE  role name the activation hands the box
#   PREP      unused (the root step is in the Dockerfile: the 3 directories are owned by agentuser)
#   MACSUFFIX last byte of the fixed MAC address (hex, 2 digits)
# Creates the activation (1 registration, tagged zae-tunnel=confine) and starts the container.
set -euo pipefail
cd "$(dirname "$0")"; . ./env.sh
N=zae-tunnel-confine-$1 RUNAS=$2 ENFORCE=$3 ROLE=$4 PREP=$5 MAC=02:5a:41:43:00:$6 PORTS=${7:-8080}
UIDARG=0; [ "$RUNAS" = user ] && UIDARG=1500
V="-v $N-state:/var/lib/amazon/ssm -v $N-etc:/etc/amazon/ssm -v $N-log:/var/log/amazon/ssm"
act=$(aws ssm create-activation --iam-role "$ROLE" --registration-limit 1 --default-instance-name "$N" \
  --description "zae-tunnel confine test" --tags Key=$TAG_KEY,Value=$TAG_VALUE --query '[ActivationId,ActivationCode]' --output text)
docker run -d --name "$N" --hostname "$N" --mac-address "$MAC" --restart no --user "$UIDARG" \
  -e AWS_REGION -e ENFORCE_ROOT_OWNERSHIP="$ENFORCE" -e APP_PORTS="$PORTS" \
  -e "SSM_ACTIVATION_ID=${act%%$'\t'*}" -e "SSM_ACTIVATION_CODE=${act##*$'\t'}" $V "$IMAGE" >/dev/null
echo "started $N as $RUNAS (activation ${act%%$'\t'*})"
