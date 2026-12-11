#!/usr/bin/env bash
# PROTOTYPE (issue #352). Puts a GitHub App's client secret where the proof's issuer
# reads it: a standard SecureString parameter, which costs nothing to keep. Run by a
# person:
#
#   AWS_PROFILE=<profile> scripts/proof-352/put-client-secret.sh <the parameter's name>
#
# The name is the stack's output `ClientSecretParameter`. The secret is read from the
# terminal, shown nowhere, and passed to AWS in a file that only you can read and that
# is removed.
set -euo pipefail

if [[ $# -ne 1 ]]; then
  echo "usage: $0 <the parameter's name>" >&2
  exit 2
fi
umask 077
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

read -r -s -p "The App's client secret: " secret
echo
if [[ -z $secret ]]; then
  echo "nothing was given" >&2
  exit 1
fi
jq -n --arg name "$1" --arg value "$secret" \
  '{Name: $name, Value: $value, Type: "SecureString", Overwrite: true}' >"$work/parameter.json"
unset secret
aws ssm put-parameter --cli-input-json "file://$work/parameter.json" >/dev/null
echo "The parameter $1 holds the secret. The issuer reads it when its Lambda next starts."
