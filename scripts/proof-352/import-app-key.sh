#!/usr/bin/env bash
# PROTOTYPE (issue #352). Imports a GitHub App's private key into the KMS key that the
# proof's stack made for it, so that the issuer signs as the App and nobody reads the
# key again. Run by a person, with credentials that may import key material:
#
#   AWS_PROFILE=<profile> scripts/proof-352/import-app-key.sh <the App's .pem> <the key's id>
#
# The key's id is the stack's output `AppKey`. The PEM is read and never printed. It
# is not deleted: delete it yourself once this says the key signs.
#
# It follows AWS's steps for asymmetric key material: the key, as PKCS#8 in DER, is
# wrapped with a one-time AES key, which is wrapped with the public key KMS gives
# (RSA_AES_KEY_WRAP_SHA_256). It needs the AWS CLI, OpenSSL 3 and xxd.
set -euo pipefail

if [[ $# -ne 2 ]]; then
  echo "usage: $0 <the App's .pem> <the key's id>" >&2
  exit 2
fi
pem=$1
key=$2

umask 077
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

bits=$(openssl pkey -in "$pem" -noout -text | sed -n '1s/[^0-9]*\([0-9]*\) bit.*/\1/p')
if [[ $bits != 2048 ]]; then
  echo "the key is $bits bits, and the stack's key takes RSA of 2048" >&2
  exit 1
fi
openssl pkcs8 -topk8 -nocrypt -in "$pem" -outform DER -out "$work/key.der"

aws kms get-parameters-for-import --key-id "$key" \
  --wrapping-algorithm RSA_AES_KEY_WRAP_SHA_256 --wrapping-key-spec RSA_4096 \
  --output json >"$work/parameters.json"
jq -r .PublicKey "$work/parameters.json" | base64 -d >"$work/wrapping.der"
jq -r .ImportToken "$work/parameters.json" | base64 -d >"$work/token"

openssl rand -out "$work/aes" 32
openssl enc -id-aes256-wrap-pad -iv A65959A6 \
  -K "$(xxd -p -c 64 "$work/aes")" -in "$work/key.der" -out "$work/key.wrapped"
openssl pkeyutl -encrypt -in "$work/aes" -out "$work/aes.wrapped" \
  -inkey "$work/wrapping.der" -keyform DER -pubin \
  -pkeyopt rsa_padding_mode:oaep -pkeyopt rsa_oaep_md:sha256 -pkeyopt rsa_mgf1_md:sha256
cat "$work/aes.wrapped" "$work/key.wrapped" >"$work/material"

aws kms import-key-material --key-id "$key" \
  --encrypted-key-material "fileb://$work/material" --import-token "fileb://$work/token" \
  --expiration-model KEY_MATERIAL_DOES_NOT_EXPIRE >/dev/null

# The proof that it took: KMS signs as RS256, and the PEM's own public half verifies it.
printf 'zae-tunnel proof 352' >"$work/message"
aws kms sign --key-id "$key" --message "fileb://$work/message" --message-type RAW \
  --signing-algorithm RSASSA_PKCS1_V1_5_SHA_256 --query Signature --output text |
  base64 -d >"$work/signature"
openssl pkey -in "$pem" -pubout -out "$work/public.pem"
openssl dgst -sha256 -verify "$work/public.pem" -signature "$work/signature" "$work/message" >/dev/null
echo "The key $key signs as the App's key. Delete $pem now."
