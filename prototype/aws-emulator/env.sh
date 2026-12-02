# source this: points the AWS CLI at the emulator started by scripts/start-emulator.sh
R="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/run"
unset AWS_PROFILE AWS_SESSION_TOKEN
export HOME="$R/home"
export AWS_EC2_METADATA_DISABLED=true
export AWS_ENDPOINT_URL="$(grep -o '"endpoint_url":"[^"]*' "$R/emu.log" | head -1 | cut -d'"' -f4)"
export AWS_CA_BUNDLE="$(grep -o '"ca_file":"[^"]*' "$R/emu.log" | head -1 | cut -d'"' -f4)"
export SSL_CERT_FILE="$AWS_CA_BUNDLE"
export AWS_ACCESS_KEY_ID=test AWS_SECRET_ACCESS_KEY=test AWS_DEFAULT_REGION=us-east-1
export AWS_PAGER=""
