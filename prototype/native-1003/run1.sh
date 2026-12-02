#!/usr/bin/env bash
# PROTOTYPE: one fresh session -> run target/debug/exp with the env given -> terminate. usage: [ENV=..] run1.sh LABEL  (appends to ../native-1003/runs.log; counts one session)
cd "$(dirname "$0")/../wasm-core"
S=$(timeout 60 uv run --with boto3 ../native-1003/start_session.py) || { echo "start failed"; exit 2; }
SID=$(echo "$S" | python3 -c 'import json,sys;print(json.load(sys.stdin)["SessionId"])')
OUT=$(echo "$S" | CONNECT_ONLY=${CONNECT_ONLY-1} timeout 60 ./target/debug/${BIN:-exp} 2>&1 | cut -c1-200)
timeout 30 uv run --with boto3 ../native-1003/start_session.py "$SID" >/dev/null 2>&1
echo "=== $(date -u +%T) $1" >> ../native-1003/runs.full.log; echo "$OUT" | sed "s/$SID/<sid>/g" >> ../native-1003/runs.full.log
R=$(echo "$OUT" | grep -E "GOT BINARY|event: ws-open|ALL ECHOED|close frame|read error|panicked|Error" | head -2 | tr "\n" " ")
echo "$(date -u +%H:%M:%S) [$1] $R" | tee -a ../native-1003/runs.log
