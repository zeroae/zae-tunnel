#!/usr/bin/env bash
# inflight.sh NODE BOX : start a 100 s Run Command, kill+restart the box while it runs, then show where the agent put the document state and what it logged
cd "$(dirname "$0")"; . ./env.sh
CID=$(aws ssm send-command --instance-ids "$1" --document-name AWS-RunShellScript --timeout-seconds 30 --parameters 'commands=["sleep 100; echo done"]' --query Command.CommandId --output text)
sleep 6
docker exec zae-tunnel-confine-$2 sh -c 'find /var/lib/amazon/ssm/mi-*/document/state -type f | sed "s|.*/state/||"; echo ---owners:; find /var/lib/amazon/ssm/mi-*/document/state -type f -exec ls -ln {} \;' | cut -c1-150
echo "== restarting"; docker restart -t 2 zae-tunnel-confine-$2 >/dev/null; sleep 45
docker exec zae-tunnel-confine-$2 sh -c 'echo "after restart:"; for s in current pending completed corrupt; do echo "$s: $(ls /var/lib/amazon/ssm/mi-*/document/state/$s | tr "\n" " ")"; done; grep -hiE "corrupt|not owned|owned by|permission|invalid owner|world|group writable" /var/log/amazon/ssm/amazon-ssm-agent.log /var/log/amazon/ssm/errors.log | tail -5' | cut -c1-300
aws ssm get-command-invocation --command-id "$CID" --instance-id "$1" --query '[Status,StatusDetails]' --output text
aws ssm cancel-command --command-id "$CID" >/dev/null 2>&1
