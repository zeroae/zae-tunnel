#!/usr/bin/env bash
# Node roles (full, minimal) and the three client roles. Policies for the clients are attached by clients.sh once the node id is known.
set -euo pipefail
cd "$(dirname "$0")"; . ./env.sh
mk() { # role trust-file
  aws iam get-role --role-name "$1" >/dev/null 2>&1 && { echo "exists $1"; return; }
  aws iam create-role --role-name "$1" --permissions-boundary "$BOUNDARY" --tags Key=$TAG_KEY,Value=$TAG_VALUE \
    --assume-role-policy-document "$(sed "s/ACCT/$ACCT/g" "$2")" >/dev/null && echo "created $1"
}
mk $NODE_ROLE policies/node-trust.json
aws iam attach-role-policy --role-name $NODE_ROLE --policy-arn arn:aws:iam::aws:policy/AmazonSSMManagedInstanceCore
mk $NODE_ROLE_MIN policies/node-trust.json
aws iam put-role-policy --role-name $NODE_ROLE_MIN --policy-name minimal --policy-document "$(cat policies/node-min.json)"
for c in $CLIENT_A $CLIENT_B $CLIENT_C; do mk $c policies/client-trust.json; done
