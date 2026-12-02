# Shared settings. Source it; do not run it.
export AWS_PROFILE="${AWS_PROFILE:-zeroae-code/ZAEPowerUserAccess}"
export AWS_REGION=us-east-1 AWS_DEFAULT_REGION=us-east-1
P=PowerUserPB-zae-tunnel-confine
NODE_ROLE=$P-node            # AmazonSSMManagedInstanceCore
NODE_ROLE_MIN=$P-node-min    # cut-down inline policy (test 6)
CLIENT_A=$P-client-a CLIENT_B=$P-client-b CLIENT_C=$P-client-c   # test 4 variants
BOUNDARY=arn:aws:iam::aws:policy/PowerUserAccess
TAG_KEY=zae-tunnel TAG_VALUE=confine
IMAGE=zae-tunnel-confine-box
DOC_PINNED=zae-tunnel-confine-port-8080        # port fixed in the document
DOC_PINNED_PARAMS=zae-tunnel-confine-port-8080-params  # fixed port, but declares parameters too
DOC_KMS=zae-tunnel-confine-port-kms
KMS_ALIAS=alias/zae-tunnel-confine
ACCT=$(aws sts get-caller-identity --query Account --output text)
# every line of captured output has the account id replaced
WHO=$(aws sts get-caller-identity --query Arn --output text | sed "s|.*/||")   # the signed-in user name, redacted from output
redact() { sed -e "s/$ACCT/<account>/g" -e "s/$WHO/<user>/g"; }
