# PROTOTYPE #480: source this.
export AWS_PAGER="" AWS_REGION=us-east-1 AWS_DEFAULT_REGION=us-east-1
eval "$(aws configure export-credentials --profile zeroae-code/ZAEPowerUserAccess --format env)"
