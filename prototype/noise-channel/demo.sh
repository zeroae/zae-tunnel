#!/usr/bin/env bash
# PROTOTYPE. One command: build, then run the demo (native agent + headless browser). No AWS. Ports 19500 (agent), 19501 (page).
set -euo pipefail
cd "$(dirname "$0")"; export CARGO_BUILD_JOBS=2
[ -d node_modules/playwright-core ] || npm i --silent playwright-core
nice -n 19 cargo build --release -p zt-agent
nice -n 19 cargo build --release -p zt-nwasm --target wasm32-unknown-unknown
.tools/bin/wasm-bindgen --target web --out-dir pkg target/wasm32-unknown-unknown/release/zt_nwasm.wasm
node run_demo.mjs
