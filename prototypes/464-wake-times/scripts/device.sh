#!/usr/bin/env bash
# PROTOTYPE #464: the device is this machine. Starts the repository's test app and the agent, in
# configuration folders under a temporary folder. usage: device.sh start|stop <workdir> <repo root>
set -euo pipefail
cmd=$1; W=$2; R=$3
case $cmd in
start)
  setsid nohup "$R/target/release/zae-tunnel-test-app" --http 18080 --echo 18081 --source 18082 --sink 18083 > "$W/testapp.log" 2>&1 &
  echo $! > "$W/testapp.pid"
  ZAE_TUNNEL_CONFIG_DIR="$W/device" setsid nohup "$R/target/release/zae-tunnel" agent run > "$W/agent.log" 2>&1 &
  echo $! > "$W/agent.pid" ;;
stop)
  for f in agent testapp; do [ -f "$W/$f.pid" ] && kill "$(cat "$W/$f.pid")" 2>/dev/null || true; done ;;
esac
