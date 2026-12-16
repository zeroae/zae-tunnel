#!/usr/bin/env bash
# PROTOTYPE #479: the folder the edge's MicroVM image is built from. It holds a throwaway sign-in and the
# secret, so it stays under work/. The broker is from the stack's outputs.
set -euo pipefail
H=$(cd "$(dirname "$0")/.." && pwd); E=$H/work/edge-image; rm -rf "$E"; mkdir -p "$E/opt/edge"
cp "$H/edge/Dockerfile" "$E/"; cp "$H/edge/start.sh" "$H/edge/target/release/edge" "$H/../../target/release/zae-tunnel" "$E/opt/edge/"
cp -r "$H/work/edge" "$E/opt/edge/config"; chmod 755 "$E/opt/edge/start.sh"
D=proto479.dev.zeroae.com
printf 'EDGE_HOSTS="t3.%s=t3 probe.%s=probe app.%s=app"\nEDGE_BROKER=%s\nEDGE_TUNNEL=desk\nPROTO_SECRET=%s\n' \
  $D $D $D "$(jq -r '.[].BrokerUrl' "$H/work/broker.json")" "$(cat "$H/work/secret")" > "$E/edge.env"
