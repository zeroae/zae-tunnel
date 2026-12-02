#!/bin/sh
# THROWAWAY. Tears down everything setup.sh/register.sh made, then lists what is left. Stop the box/client processes first (by PID).
set -u
cd "$(dirname "$0")"
export AWS_PROFILE=${AWS_PROFILE:-zeroae-code/ZAEPowerUserAccess} AWS_REGION=us-east-1 AWS_PAGER=
B=$(cat state/bucket)
# 1. empty the bucket, including every version and incomplete multipart upload, then delete it
aws s3 rm "s3://$B" --recursive >/dev/null 2>&1
aws s3api list-multipart-uploads --bucket "$B" --query 'Uploads[].[Key,UploadId]' --output text 2>/dev/null | while read -r K U; do [ -n "$K" ] && [ "$K" != None ] && aws s3api abort-multipart-upload --bucket "$B" --key "$K" --upload-id "$U"; done
aws s3api delete-bucket --bucket "$B"
# 2. deregister every managed node tagged zae-tunnel=bulk, delete the activations
for I in $(aws ssm describe-instance-information --filters Key=tag:zae-tunnel,Values=bulk --query 'InstanceInformationList[].InstanceId' --output text); do aws ssm deregister-managed-instance --instance-id "$I"; done
for A in $(aws ssm describe-activations --query "ActivationList[?DefaultInstanceName=='zae-tunnel-bulk'].ActivationId" --output text); do aws ssm delete-activation --activation-id "$A"; done
# 3. role and inline policy
aws iam delete-role-policy --role-name PowerUserPB-zae-tunnel-bulk-node --policy-name PowerUserPB-zae-tunnel-bulk-node-policy
aws iam delete-role --role-name PowerUserPB-zae-tunnel-bulk-node
echo "== left (each should be empty / not found):"
echo -n "bucket: "; aws s3api head-bucket --bucket "$B" 2>&1 | head -c 80; echo
echo -n "buckets named zae-tunnel-bulk-*: "; aws s3api list-buckets --query "Buckets[?starts_with(Name,'zae-tunnel-bulk-')].Name" --output text; echo
echo -n "managed nodes tagged bulk: "; aws ssm describe-instance-information --filters Key=tag:zae-tunnel,Values=bulk --query 'InstanceInformationList[].InstanceId' --output text; echo
echo -n "all registered nodes with the tag (incl. not-yet-seen): "; aws ssm describe-instance-information --query "InstanceInformationList[?contains(Name||'', 'zae-tunnel-bulk')].InstanceId" --output text; echo
echo -n "activations named zae-tunnel-bulk: "; aws ssm describe-activations --query "ActivationList[?DefaultInstanceName=='zae-tunnel-bulk'].ActivationId" --output text; echo
echo -n "roles PowerUserPB-zae-tunnel-bulk-*: "; aws iam list-roles --query "Roles[?starts_with(RoleName,'PowerUserPB-zae-tunnel-bulk')].RoleName" --output text; echo
echo -n "the other zae-tunnel-* roles (must still exist, untouched): "; aws iam list-roles --query "Roles[?starts_with(RoleName,'PowerUserPB-zae-tunnel')].RoleName" --output text
