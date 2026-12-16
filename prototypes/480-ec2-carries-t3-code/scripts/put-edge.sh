#!/usr/bin/env bash
# PROTOTYPE #480: replaces the edge's program on the running machine and restarts it.
set -euo pipefail
H=$(cd "$(dirname "$0")/.." && pwd); . "$H/scripts/env.sh"; B=$(jq -r '.[] | .BucketName // empty' "$H/work/base.json")
aws s3 cp --only-show-errors "$H/edge/target/release/edge" "s3://$B/bundle/edge"
U=$(aws s3 presign "s3://$B/bundle/edge" --expires-in 600)
"$H/scripts/on-edge.sh" "curl -fsS -o /opt/edge/edge.new '$U' && chmod 755 /opt/edge/edge.new && mv /opt/edge/edge.new /opt/edge/edge && systemctl restart edge && sleep 1 && systemctl is-active edge"
