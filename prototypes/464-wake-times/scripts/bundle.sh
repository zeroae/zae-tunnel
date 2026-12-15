#!/usr/bin/env bash
# PROTOTYPE #464: makes the edge bundle and uploads it to the prototype's bucket, then prints
# presigned addresses (JSON) that user data of a machine reads once. Secrets stay in $W, uncommitted.
# usage: bundle.sh <workdir> <repo root> <bucket>
set -euo pipefail
W=$1; R=$2; BUCKET=$3; P=$R/prototypes/464-wake-times
rm -rf "$W/bundle" && mkdir -p "$W/bundle"
tar czf "$W/bundle/edge.tgz" -C "$P/edge" Caddyfile run-caddy.sh run-connect.sh setup-ubuntu.sh
tar czf "$W/bundle/config.tgz" -C "$W/me" .
cp "$R/target/release/zae-tunnel" "$W/bundle/zae-tunnel"; cp "$W/caddy" "$W/bundle/caddy"
for f in edge.tgz config.tgz zae-tunnel caddy; do aws s3 cp --only-show-errors "$W/bundle/$f" "s3://$BUCKET/bundle/$f"; done
jq -n --arg a "$(aws s3 presign s3://$BUCKET/bundle/edge.tgz --expires-in 43000)" \
      --arg b "$(aws s3 presign s3://$BUCKET/bundle/config.tgz --expires-in 43000)" \
      --arg c "$(aws s3 presign s3://$BUCKET/bundle/zae-tunnel --expires-in 43000)" \
      --arg d "$(aws s3 presign s3://$BUCKET/bundle/caddy --expires-in 43000)" \
      '{edge:$a, config:$b, zae:$c, caddy:$d}' > "$W/urls.json"
