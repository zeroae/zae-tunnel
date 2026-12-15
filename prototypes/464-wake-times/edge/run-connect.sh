#!/usr/bin/env bash
# PROTOTYPE #464: the edge is a client of the tunnel: it opens the device's http service at a port.
set -euo pipefail
set -a; . /etc/edge.env; set +a
export ZAE_TUNNEL_CONFIG_DIR=/opt/edge/config
exec /opt/edge/zae-tunnel connect "$BROKER/$TUNNEL" "http:$CONNECT_PORT"
