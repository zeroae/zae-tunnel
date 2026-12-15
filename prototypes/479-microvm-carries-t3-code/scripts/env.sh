# PROTOTYPE #479: source this. Credentials of the prototype's profile, in the environment only.
export AWS_PAGER="" AWS_REGION=us-east-1 AWS_DEFAULT_REGION=us-east-1
eval "$(aws configure export-credentials --profile zeroae-code/ZAEPowerUserAccess --format env)"
