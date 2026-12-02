#!/usr/bin/env bash
# One probe each: does the emulator enforce IAM (explicit deny, implicit deny, tag condition) per service?
# Needs a running emulator (scripts/start-emulator.sh) and out/instance.txt, out/kms_key.txt from probe-all.sh.
cd "$(dirname "$0")/.."; source ./env.sh
I=$(cat out/instance.txt); K=$(cat out/kms_key.txt)
head -c 32 /dev/zero > out/digest.bin
role() { # name policy
  aws iam create-role --role-name "$1" --assume-role-policy-document '{"Version":"2012-10-17","Statement":[{"Effect":"Allow","Principal":{"AWS":"*"},"Action":"sts:AssumeRole"}]}' >/dev/null 2>&1
  aws iam put-role-policy --role-name "$1" --policy-name p --policy-document "$2"
}
role zt-deny '{"Version":"2012-10-17","Statement":[{"Effect":"Deny","Action":"*","Resource":"*"}]}'
role zt-nothing '{"Version":"2012-10-17","Statement":[{"Effect":"Allow","Action":"s3:ListAllMyBuckets","Resource":"*"}]}'
role zt-tagcond '{"Version":"2012-10-17","Statement":[{"Effect":"Allow","Action":"ssm:StartSession","Resource":"*","Condition":{"StringEquals":{"ssm:resourceTag/zt:tunnel":"other"}}}]}'
for r in zt-deny zt-nothing zt-tagcond; do
  read -r A B C < <(aws sts assume-role --role-arn arn:aws:iam::000000000000:role/$r --role-session-name probe --query 'Credentials.[AccessKeyId,SecretAccessKey,SessionToken]' --output text)
  echo "=== role $r"
  ( export AWS_ACCESS_KEY_ID=$A AWS_SECRET_ACCESS_KEY=$B AWS_SESSION_TOKEN=$C
    t() { echo -n "$1: "; shift; timeout 20 "$@" 2>&1 | sed 's/"TokenValue":"[^"]*"/"TokenValue":"<redacted>"/' | head -c 230 | tr -d '\n'; echo; }
    t "dynamodb DescribeTable" aws dynamodb describe-table --table-name zt-broker --query Table.TableStatus --output text
    t "kms Sign" aws kms sign --key-id $K --message-type DIGEST --signing-algorithm ECDSA_SHA_256 --message fileb://out/digest.bin --query Signature --output text
    t "ssm CreateActivation" aws ssm create-activation --iam-role zt-ssm-role --query ActivationId --output text
    t "ssm StartSession" curl -sS --cacert "$AWS_CA_BUNDLE" --aws-sigv4 "aws:amz:us-east-1:ssm" --user "$A:$B" -H "x-amz-security-token: $C" -X POST "$AWS_ENDPOINT_URL/" -H 'Content-Type: application/x-amz-json-1.1' -H "X-Amz-Target: AmazonSSM.StartSession" -d "{\"Target\":\"$I\",\"DocumentName\":\"ZtPort\"}"
  )
done
echo "=== throttling: 300 back-to-back DescribeTable calls"
ok=0; other=0
for _ in $(seq 300); do c=$(curl -s -o /dev/null -w '%{http_code}' --cacert "$AWS_CA_BUNDLE" -X POST "$AWS_ENDPOINT_URL/" -H 'Content-Type: application/x-amz-json-1.0' -H 'X-Amz-Target: DynamoDB_20120810.DescribeTable' -H 'Authorization: AWS4-HMAC-SHA256 Credential=t/20261202/us-east-1/dynamodb/aws4_request, SignedHeaders=host, Signature=0' -d '{"TableName":"zt-broker"}'); [ "$c" = 200 ] && ok=$((ok+1)) || other=$((other+1)); done
echo "200s=$ok other=$other"
