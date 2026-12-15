#!/usr/bin/env bash
/opt/edge/run-connect.sh &
/opt/edge/update-dns.sh &
exec /opt/edge/run-caddy.sh
