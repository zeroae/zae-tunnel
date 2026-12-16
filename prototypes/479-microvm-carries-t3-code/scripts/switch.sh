#!/usr/bin/env bash
# PROTOTYPE #479: put the edge of another size behind the front. usage: switch.sh <memMiB>
set -euo pipefail
H=$(cd "$(dirname "$0")/.." && pwd); . "$H/scripts/env.sh"; cd "$H"
read -r OLD _ < work/edge.id || true
for i in $(aws lambda-microvms list-microvms --query "items[?state!='TERMINATED'].microvmId" --output text); do aws lambda-microvms terminate-microvm --microvm-identifier "$i" >/dev/null; done
F=$(jq -r '.[].ResolverName' work/front.json)
arn=$(jq -r .imageArn "work/zae-tunnel-proto-479-edge-$1.json")
env=$(aws lambda get-function-configuration --function-name "$F" --query Environment --output json | jq -c --arg a "$arn" '.Variables.IMAGE=$a')
aws lambda update-function-configuration --function-name "$F" --environment "$env" >/dev/null
aws lambda wait function-updated-v2 --function-name "$F"
scripts/mvm.sh run "zae-tunnel-proto-479-edge-$1" 900 > work/edge.id
# a record that is past its time, so that the function asks the resolver until the resolver's own is seen
K=$(jq -r '.[].KvsArn' work/front.json)
aws cloudfront-keyvaluestore put-key --kvs-arn "$K" --key mvm --value "0|x|x" --if-match "$(aws cloudfront-keyvaluestore describe-key-value-store --kvs-arn "$K" --query ETag --output text)" >/dev/null
sleep 60
curl -s -H "x-proto-secret: $(cat work/secret)" https://probe.proto479.dev.zeroae.com/__stats; echo
