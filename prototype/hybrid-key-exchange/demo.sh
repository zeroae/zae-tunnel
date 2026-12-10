#!/usr/bin/env bash
# PROTOTYPE (issue #298). Runs the tests, the browser demo and the sizes; keeps the output
# under evidence/. See README.md for what it needs.
set -euo pipefail
cd "$(dirname "$0")"
tools=$PWD/.tools/bin
[ -x "$tools/wasm-bindgen" ] || cargo install --root "$PWD/.tools" wasm-bindgen-cli --version 0.2.130 --locked
[ -x "$tools/wasm-opt" ] || cargo install --root "$PWD/.tools" wasm-opt --version 0.133.0 --locked
[ -d node_modules/playwright-core ] || npm install --no-audit --no-fund
mkdir -p evidence

cargo test -q -p interop -- --nocapture --test-threads=1 2>&1 | tee evidence/tests.txt
cargo build -q --release -p agent
cargo build -q --release -p client --target wasm32-unknown-unknown
"$tools/wasm-bindgen" --target web --out-dir web/pkg target/wasm32-unknown-unknown/release/client.wasm
./sizes.sh | tee evidence/sizes.txt
mkdir -p web/pkg-clatter && cp target/sizes/c-clatter-alone-hybrid-only/client{.js,_bg.wasm} web/pkg-clatter/
node run_demo.mjs | tee evidence/browser.txt
python3 -I jwk_sizes.py | tee evidence/jwk_sizes.txt
git diff --numstat "$(git log --format=%h --grep="source as published" -1)" -- crates/snow | tee evidence/snow_diff.txt
