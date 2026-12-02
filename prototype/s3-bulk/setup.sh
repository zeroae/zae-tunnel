#!/bin/sh
# THROWAWAY. Creates the bucket, the node role (+ inline policy) and a one-use activation. Needs a signed-in ZAEPowerUserAccess.
# Names go to state/ (git-ignored). Nothing secret is printed.
set -eu
cd "$(dirname "$0")"; mkdir -p state
export AWS_PROFILE=${AWS_PROFILE:-zeroae-code/ZAEPowerUserAccess} AWS_REGION=us-east-1 AWS_PAGER=
ROLE=PowerUserPB-zae-tunnel-bulk-node
[ -f state/bucket ] || echo "zae-tunnel-bulk-$(head -c 6 /dev/urandom | od -An -tx1 | tr -d ' \n')" > state/bucket
B=$(cat state/bucket)
if ! aws s3api head-bucket --bucket "$B" 2>/dev/null; then
  aws s3api create-bucket --bucket "$B" >/dev/null
fi
aws s3api put-public-access-block --bucket "$B" --public-access-block-configuration BlockPublicAcls=true,IgnorePublicAcls=true,BlockPublicPolicy=true,RestrictPublicBuckets=true
aws s3api put-bucket-lifecycle-configuration --bucket "$B" --lifecycle-configuration '{"Rules":[{"ID":"expire-1d","Status":"Enabled","Filter":{"Prefix":""},"Expiration":{"Days":1},"AbortIncompleteMultipartUpload":{"DaysAfterInitiation":1}}]}'
cat > state/trust.json <<'J'
{"Version":"2012-10-17","Statement":[{"Effect":"Allow","Principal":{"Service":"ssm.amazonaws.com"},"Action":"sts:AssumeRole"}]}
J
# The node's S3 access is confined to the prefix named by its own aws:userid (ROLEID:<instance id>).
cat > state/policy.json <<J
{"Version":"2012-10-17","Statement":[
 {"Sid":"Ssm","Effect":"Allow","Action":["ssm:UpdateInstanceInformation","ssmmessages:CreateControlChannel","ssmmessages:CreateDataChannel","ssmmessages:OpenControlChannel","ssmmessages:OpenDataChannel"],"Resource":"*"},
 {"Sid":"OwnPrefixObjects","Effect":"Allow","Action":["s3:GetObject","s3:PutObject","s3:DeleteObject","s3:AbortMultipartUpload","s3:ListMultipartUploadParts"],"Resource":"arn:aws:s3:::$B/\${aws:userid}/*"},
 {"Sid":"OwnPrefixList","Effect":"Allow","Action":["s3:ListBucket","s3:ListBucketMultipartUploads"],"Resource":"arn:aws:s3:::$B","Condition":{"StringLike":{"s3:prefix":"\${aws:userid}/*"}}}
]}
J
aws iam get-role --role-name $ROLE >/dev/null 2>&1 || aws iam create-role --role-name $ROLE --assume-role-policy-document file://state/trust.json --permissions-boundary arn:aws:iam::aws:policy/PowerUserAccess --max-session-duration 3600 >/dev/null
aws iam put-role-policy --role-name $ROLE --policy-name PowerUserPB-zae-tunnel-bulk-node-policy --policy-document file://state/policy.json
echo "bucket $B, role $ROLE ready"
