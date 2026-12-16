#!/usr/bin/env bash
# PROTOTYPE #480: after 24 quiet minutes: which sessions live, how old, and what each end logged.
set -uo pipefail
H=$(cd "$(dirname "$0")/.." && pwd); cd "$H"; sleep 1440; . scripts/env.sh
date -u +"at %T UTC"
aws ssm describe-sessions --state Active --query 'Sessions[?contains(Owner,`proto-broker`)].[SessionId,StartDate]' --output text | awk '{print "  live …" substr($1,length($1)-7), $2}'
echo "-- agent, since the kill:"; docker logs -t --since 2026-12-16T05:53:20Z zae-proto480-device 2>&1 | sed -E 's/\.[0-9]+Z/Z/' | cut -c1-200
echo "-- edge:"; scripts/on-edge.sh "journalctl -u edge --no-pager -o cat --since @1797400409 | grep -v '^$' | cut -c1-200"
curl -s -m 60 -o /dev/null -w "request %{http_code} %{time_total}s\n" -H "x-proto-secret: $(cat work/secret)" -b __Host-zt-awake=9999999999 https://probe.proto480.dev.zeroae.com/
sleep 10
aws ssm describe-sessions --state Active --query 'Sessions[?contains(Owner,`proto-broker`)].[SessionId,StartDate]' --output text | awk '{print "  live …" substr($1,length($1)-7), $2}'
echo "-- CPU credits"
I=$(jq -r .InstanceId work/edge.json)
for m in CPUCreditBalance CPUCreditUsage CPUSurplusCreditBalance CPUSurplusCreditsCharged CPUUtilization; do
  s=Average; case $m in CPUCreditUsage|CPUSurplusCreditsCharged) s=Sum;; esac
  aws cloudwatch get-metric-statistics --namespace AWS/EC2 --metric-name $m --dimensions Name=InstanceId,Value=$I --start-time 2026-12-16T03:00:00Z --end-time $(date -u +%FT%TZ) --period 300 --statistics $s --query "sort_by(Datapoints,&Timestamp)[].[Timestamp,$s]" --output json | jq -c --arg m $m '{metric:$m, points: map([.[0][11:16], (.[1]*100|round/100)])}'
done
