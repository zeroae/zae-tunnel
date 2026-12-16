#!/usr/bin/env bash
# PROTOTYPE #480: makes tunnel desk[N] as the throwaway user and registers it in the Nth device container.
set -euo pipefail
H=$(cd "$(dirname "$0")/.." && pwd); T=$H/../../target/release/zae-tunnel; export ZAE_TUNNEL_CONFIG_DIR=$H/work/me
n=${1:-1}; s=$([ "$n" = 1 ] || echo "-$n"); name=desk$([ "$n" = 1 ] || echo "$n"); c=zae-proto480-device$s
exec_in() { docker exec -i "$c" bash -c "export ZAE_TUNNEL_CONFIG_DIR=\$HOME/zt; $1"; }
"$T" create "$name" | tail -1 | exec_in "/opt/app/bin/zae-tunnel create >/dev/null"
for p in t3=23995 probe=18096 app=18080; do exec_in "/opt/app/bin/zae-tunnel service add $name ${p%=*} ${p#*=}" >/dev/null; done
"$T" list | grep -c "$name"
