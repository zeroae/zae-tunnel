#!/bin/sh
# THROWAWAY. Bulk test app on this machine's 127.0.0.1:19400 (the only port our agent forwards to). PID in agent/state/app.pid
cd "$(dirname "$0")"; mkdir -p agent/state
nohup python3 rate_app.py 19400 agent/state/app.log > agent/state/app.out 2>&1 &
echo $! > agent/state/app.pid; echo "app pid $(cat agent/state/app.pid)"
