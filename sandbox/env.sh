# Shared settings for the sandbox scripts. Source it; do not run it.
export AWS_PROFILE="${AWS_PROFILE:-zeroae-code/ZAEPowerUserAccess}"
export AWS_REGION=us-east-1 AWS_DEFAULT_REGION=us-east-1
NODE_ROLE=PowerUserPB-zae-tunnel-sandbox-node
CLIENT_ROLE=PowerUserPB-zae-tunnel-sandbox-client
BOUNDARY=arn:aws:iam::aws:policy/PowerUserAccess
TAG_KEY=zae-tunnel TAG_VALUE=sandbox
IMAGE=zae-tunnel-sandbox-box CONTAINER=zae-tunnel-sandbox-box VOLUME=zae-tunnel-sandbox-ssm
APP_PORT=8080
