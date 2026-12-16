#!/usr/bin/env bash
# PROTOTYPE #480: uploads the machine's programs and throwaway sign-in, and writes the presigned
# addresses that its user data reads once. Nothing of this is committed.
set -euo pipefail
H=$(cd "$(dirname "$0")/.." && pwd); . "$H/scripts/env.sh"; W=$H/work; rm -rf "$W/bundle"; mkdir -p "$W/bundle"
B=$(jq -r '.[] | .BucketName // empty' "$W/base.json")
tar czf "$W/bundle/config.tgz" -C "$W/edge" .
cp "$H/../../target/release/zae-tunnel" "$H/edge/target/release/edge" "$W/bundle/"
for f in config.tgz zae-tunnel edge; do aws s3 cp --only-show-errors "$W/bundle/$f" "s3://$B/bundle/$f"; done
p() { aws s3 presign "s3://$B/bundle/$1" --expires-in 3600; }
jq -n --arg c "$(p config.tgz)" --arg z "$(p zae-tunnel)" --arg e "$(p edge)" '{config:$c, zae:$z, edge:$e}' > "$W/urls.json"
