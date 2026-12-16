#!/usr/bin/env bash
# PROTOTYPE #480: deploys (or updates) the machine, waker and distribution.
set -euo pipefail
H=$(cd "$(dirname "$0")/.." && pwd); . "$H/scripts/env.sh"
export PROTO_SECRET=$(cat "$H/work/secret") BROKER=$(jq -r '.[] | .BrokerUrl // empty' "$H/work/base.json")
export EDGE_URLS_FILE=$H/work/urls.json WAKER_DIR=$H/work/waker AMI=ami-03e203d606963c02c
cp "$H/cdk/waker/index.py" "$H/work/waker/"
"$H/scripts/cdk.sh" deploy zae-tunnel-proto-480-edge --require-approval never --outputs-file ../work/edge-cdk.json
jq ".[]" "$H/work/edge-cdk.json" > "$H/work/edge.json"
