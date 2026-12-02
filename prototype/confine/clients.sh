#!/usr/bin/env bash
# clients.sh NODEID : attach the three client policies (a, b, c) naming that node
set -euo pipefail
cd "$(dirname "$0")"; . ./env.sh
for v in a b c; do
  r=$P-client-$v
  aws iam put-role-policy --role-name $r --policy-name variant-$v \
    --policy-document "$(sed -e "s/ACCT/$ACCT/g" -e "s/NODE/$1/g" policies/client-$v.json)"
  echo "attached variant-$v to $r"
done
