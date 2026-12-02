#!/usr/bin/env bash
# minrole-iter.sh POLICYFILE : replace the inline policy of the min node role, restart box m0 (new control channel), report node status
cd "$(dirname "$0")"; . ./env.sh
aws iam put-role-policy --role-name $NODE_ROLE_MIN --policy-name minimal --policy-document "file://$1" && echo "policy now: $(python3 -c 'import json,sys;print([a for s in json.load(open(sys.argv[1]))["Statement"] for a in s["Action"]])' $1)"
sleep 200
docker restart -t 5 zae-tunnel-confine-m0 >/dev/null; sleep 40
aws ssm describe-instance-information --filters Key=InstanceIds,Values=mi-02cd393e3227e8ef7 --query 'InstanceInformationList[].[InstanceId,PingStatus,LastPingDateTime]' --output text
docker logs --since 50s zae-tunnel-confine-m0 2>&1 | grep -iE 'denied|not authorized|ERROR|fail' | grep -v product_uuid | redact | cut -c1-300 | sort | uniq -c | head -8
