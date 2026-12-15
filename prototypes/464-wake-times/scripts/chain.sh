#!/usr/bin/env bash
# PROTOTYPE #464: one background command that runs the chains that do not share a resource, in parallel.
# usage: chain.sh <phase>   (1: Fargate, MicroVM and the long WebSockets; 2: the EC2 machine)
. /tmp/claude-1000/env464
cd "$P/scripts"; export CFG=$W/cfg.json IMG
mkdir -p "$P/results/logs"
L=$P/results/logs
export KEEP_FILE=$W/keep-sessions.txt
case $1 in
ws)
  # the 2-hour WebSocket on the EC2 machine, with the wake chains of the other candidates beside it; its session is kept
  EF=$(jq -r .ec2.domainFn $CFG)
  : > $KEEP_FILE
  setsid nohup node ws.mjs https://$EF ec2 12 125 > $L/ws-ec2.log 2>&1 &
  echo $! > $W/ws-ec2.pid ;;
others)
  node wake.mjs fargate og 20 $P/results/fargate-og.jsonl --quick 5 --settle 20 > $L/fargate-og.log 2>&1
  node wake.mjs fargate fn 8 $P/results/fargate-fn.jsonl --quick 3 --settle 5 > $L/fargate-fn.log 2>&1
  node mvm.mjs new 20 $P/results/mvm-new.jsonl > $L/mvm-new.log 2>&1
  OUT=$P/results/mvm-rate.jsonl node mvm-extra.mjs rate > $L/mvm-rate.log 2>&1
  OUT=$P/results/mvm-idle.jsonl node mvm-extra.mjs idle > $L/mvm-idle.log 2>&1 ;;
ec2)
  node wake.mjs ec2 og 20 $P/results/ec2-og.jsonl --quick 5 --settle 20 > $L/ec2-og.log 2>&1
  node wake.mjs ec2h og 20 $P/results/ec2h-og.jsonl --quick 5 --settle 20 > $L/ec2h-og.log 2>&1
  node wake.mjs ec2 fn 8 $P/results/ec2-fn.jsonl --quick 3 --settle 5 > $L/ec2-fn.log 2>&1
  OUT=$P/results/methods.jsonl node methods.mjs > $L/methods.log 2>&1 ;;
esac
