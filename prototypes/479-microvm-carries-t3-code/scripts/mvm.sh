#!/usr/bin/env bash
# PROTOTYPE #479: MicroVM images and MicroVMs.
# usage: mvm.sh image <name> <folder> <memMiB>    zip the folder, create the image, wait for it
#        mvm.sh run <image-name> [idle-s]         run one, wait until RUNNING; prints "id endpoint"
#        mvm.sh token <id>                        a token for all ports, 60 minutes
set -euo pipefail
H=$(cd "$(dirname "$0")/.." && pwd); . "$H/scripts/env.sh"
BUCKET=$(jq -r '.[].BucketName' "$H/work/base.json"); ROLE=$(jq -r '.[].MvmBuildRoleArn' "$H/work/base.json")
C=arn:aws:lambda:us-east-1:aws:network-connector:aws-network-connector
case $1 in
image)
  name=$2; (cd "$3" && rm -f "$H/work/$name.zip" && zip -qr "$H/work/$name.zip" .)
  aws s3 cp --only-show-errors "$H/work/$name.zip" "s3://$BUCKET/$name.zip"
  aws lambda-microvms create-microvm-image --name "$name" --base-image-arn arn:aws:lambda:us-east-1:aws:microvm-image:al2023-1 \
    --build-role-arn "$ROLE" --code-artifact "uri=s3://$BUCKET/$name.zip" --cpu-configurations architecture=ARM_64 \
    --resources "minimumMemoryInMiB=$4" --egress-network-connectors "$C:INTERNET_EGRESS" --tags zae-tunnel-prototype=479 --output json > "$H/work/$name.json"
  for i in $(seq 1 110); do
    s=$(aws lambda-microvms get-microvm-image --image-identifier "$(jq -r .imageArn "$H/work/$name.json")" --query state --output text)
    case $s in CREATING|UPDATING) sleep 5 ;; *) echo "$name $s"; break ;; esac
  done ;;
run)
  arn=$(jq -r .imageArn "$H/work/$2.json")
  id=$(aws lambda-microvms run-microvm --image-identifier "$arn" \
    --ingress-network-connectors "$C:HTTP_INGRESS" --egress-network-connectors "$C:INTERNET_EGRESS" \
    --idle-policy "{\"autoResumeEnabled\":true,\"maxIdleDurationSeconds\":${3:-600},\"suspendedDurationSeconds\":3600}" \
    --maximum-duration-in-seconds 14400 --query microvmId --output text)
  for i in $(seq 1 120); do
    s=$(aws lambda-microvms get-microvm --microvm-identifier "$id" --query state --output text)
    [ "$s" = RUNNING ] && break; sleep 1
  done
  echo "$id $(aws lambda-microvms get-microvm --microvm-identifier "$id" --query endpoint --output text)" ;;
token)
  aws lambda-microvms create-microvm-auth-token --microvm-identifier "$2" --expiration-in-minutes 60 \
    --allowed-ports '[{"allPorts":{}}]' --query 'authToken."X-aws-proxy-auth"' --output text ;;
esac
