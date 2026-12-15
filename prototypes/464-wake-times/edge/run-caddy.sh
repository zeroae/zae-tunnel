#!/usr/bin/env bash
# PROTOTYPE #464: starts Caddy with the times of the machine's boot and of the program's start.
set -euo pipefail
set -a; . /etc/edge.env; set +a
now=$(date +%s.%N)
export EDGE_PROC_START=$now
# When process 1 began (the machine's boot on EC2, the container's start on Fargate and in a MicroVM).
export EDGE_BOOT=$(awk -v n="$now" -v u="$(cut -d' ' -f1 /proc/uptime)" -v s="$(awk '{print $22}' /proc/1/stat)" 'BEGIN{printf "%.3f", n-u+s/100}')
export EDGE_BORN=$now
exec /opt/edge/caddy run --config /opt/edge/Caddyfile --adapter caddyfile
