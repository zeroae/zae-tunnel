#!/usr/bin/env bash
# PROTOTYPE #464: turns an Ubuntu 24.04 arm64 machine into the edge. Run as root with
# /opt/edge holding zae-tunnel, caddy, config/ and /etc/edge.env written.
set -euo pipefail
chmod +x /opt/edge/*.sh /opt/edge/zae-tunnel /opt/edge/caddy
cat > /etc/systemd/system/edge-connect.service <<'U'
[Unit]
Description=edge: zae-tunnel connect
StartLimitIntervalSec=0
After=network-online.target
Wants=network-online.target
[Service]
ExecStart=/opt/edge/run-connect.sh
Restart=always
RestartSec=1
[Install]
WantedBy=multi-user.target
U
cat > /etc/systemd/system/edge-caddy.service <<'U'
[Unit]
Description=edge: caddy
StartLimitIntervalSec=0
After=network-online.target edge-connect.service
Wants=network-online.target
[Service]
ExecStart=/opt/edge/run-caddy.sh
Restart=always
RestartSec=1
LimitNOFILE=65536
[Install]
WantedBy=multi-user.target
U
systemctl daemon-reload
systemctl enable --now edge-connect.service edge-caddy.service
