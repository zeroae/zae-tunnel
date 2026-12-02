#!/bin/sh
# THROWAWAY. (Re)start our agent with the given settings in the environment (OWN_PAYLOAD, OWN_WINDOW_BYTES, OWN_ACK_MS ...).
# Forwards ONLY to 127.0.0.1:19400. Stops a previous instance by PID first. Log: agent/state/agent.log, PID: agent/state/agent.pid
cd "$(dirname "$0")/agent"
[ -f state/agent.pid ] && kill "$(cat state/agent.pid)" 2>/dev/null && sleep 1
export OWN_AGENT_VERSION=${OWN_AGENT_VERSION:-3.3.5828.0}
nohup ./target/release/own-agent run 127.0.0.1:19400 > state/agent.log 2>&1 &
echo $! > state/agent.pid; echo "agent pid $(cat state/agent.pid)"
