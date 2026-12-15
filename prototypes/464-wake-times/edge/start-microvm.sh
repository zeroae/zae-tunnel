#!/usr/bin/env bash
mkdir -p /var/log/edge
( while true; do /opt/edge/run-connect.sh >> /var/log/edge/connect.log 2>&1; echo "connect exited at $(date +%s.%N)" >> /var/log/edge/connect.log; sleep 1; done ) &
exec /opt/edge/run-caddy.sh
