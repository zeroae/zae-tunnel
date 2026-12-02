#!/usr/bin/env bash
# One command: build the wasm core, start an echo server in the sandbox box, drive the page in headless Chromium, clean up.
# Needs: signed-in profile zeroae-code/ZAEPowerUserAccess, sandbox box running, wasm-bindgen-cli in .tools/ (see README).
set -euo pipefail
cd "$(dirname "$0")"
[ -d node_modules/playwright-core ] || npm i --silent playwright-core
cargo build -p zt-wasm --target wasm32-unknown-unknown --release
.tools/bin/wasm-bindgen --target web --out-dir pkg target/wasm32-unknown-unknown/release/zt_wasm.wasm
./getcreds.sh
docker cp echo_ws.py zae-tunnel-sandbox-box:/tmp/echo_ws.py
docker exec -d zae-tunnel-sandbox-box python3 /tmp/echo_ws.py 9101
trap 'docker exec zae-tunnel-sandbox-box python3 -c "
import os
for p in os.listdir(\"/proc\"):
    if p.isdigit():
        try: c=open(f\"/proc/{p}/cmdline\",\"rb\").read().split(b\"\\0\")
        except Exception: continue
        if c[:3]==[b\"python3\",b\"/tmp/echo_ws.py\",b\"9101\"]: os.kill(int(p),15)
"' EXIT
sleep 1
node run_demo.mjs   # opens one session (~$0.05) and terminates it
