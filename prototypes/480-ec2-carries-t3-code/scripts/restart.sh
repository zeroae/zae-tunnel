#!/usr/bin/env bash
# PROTOTYPE #480: the session's age, then the edge's program restarted in an orderly way and killed, each
# followed by one request. Prints sessions and both ends' log lines.
set -uo pipefail
H=$(cd "$(dirname "$0")/.." && pwd); . "$H/scripts/env.sh"; cd "$H"
sessions() { date -u +"at %T UTC"; aws ssm describe-sessions --state Active --query 'Sessions[?contains(Owner,`proto-broker`)].[SessionId,StartDate]' --output text | awk '{print "  live …" substr($1,length($1)-7), $2}'; }
get() { curl -s -m 60 -o /dev/null -w "request %{http_code} %{time_total}s\n" -H "x-proto-secret: $(cat work/secret)" -b __Host-zt-awake=9999999999 https://probe.proto480.dev.zeroae.com/; }
get; sessions
for how in "systemctl restart edge" "systemctl kill -s SIGKILL edge"; do
  sleep 5; T=$(date +%s); echo "== $how"; date -u +"at %T UTC"
  scripts/on-edge.sh "$how && sleep 3 && systemctl is-active edge"
  get; sleep 20; sessions
  echo "-- agent:"; docker logs -t --since "$T" zae-proto480-device 2>&1 | sed -E 's/\.[0-9]+Z/Z/' | cut -c1-200
  echo "-- edge:"; scripts/on-edge.sh "journalctl -u edge --no-pager -o cat --since @$T | cut -c1-200"
done
