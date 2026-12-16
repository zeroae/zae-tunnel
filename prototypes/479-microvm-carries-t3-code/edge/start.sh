#!/bin/bash
set -a; . /etc/edge.env; set +a
export ZAE_TUNNEL_CONFIG_DIR=/opt/edge/config
exec /opt/edge/edge
