#!/usr/bin/env bash
# PROTOTYPE (issue #306). Runs the tests, the sizes and the browser demo; keeps the output
# under evidence/. See README.md for what it needs.
set -euo pipefail
cd "$(dirname "$0")"
tools=$PWD/.tools/bin
[ -x "$tools/wasm-bindgen" ] || cargo install --root "$PWD/.tools" wasm-bindgen-cli --version 0.2.130 --locked
[ -x "$tools/wasm-opt" ] || cargo install --root "$PWD/.tools" wasm-opt --version 0.133.0 --locked
[ -d node_modules/playwright-core ] || npm install --no-audit --no-fund
mkdir -p evidence

cargo test -q -p hfs -- --nocapture --test-threads=1 2>target/tests_stderr.log | tee evidence/tests.txt
./snow_tests.sh | tee evidence/snow_own_tests.txt
cargo build -q --release -p agent
cargo build -q --release -p client --target wasm32-unknown-unknown
"$tools/wasm-bindgen" --target web --out-dir web/pkg target/wasm32-unknown-unknown/release/client.wasm
./sizes.sh | tee evidence/sizes.txt
node run_demo.mjs | tee evidence/browser.txt
./interop.sh | tee evidence/interop.txt
# Where each build's random bytes can come from: no getrandom in the client's tree.
{
  echo '$ cargo tree -p client --target wasm32-unknown-unknown -e normal -i getrandom'
  cargo tree -p client --target wasm32-unknown-unknown -e normal -i getrandom 2>&1 | grep "^error" || true
  echo '$ cargo tree -p client --target wasm32-unknown-unknown -e normal'
  cargo tree -p client --target wasm32-unknown-unknown -e normal 2>/dev/null | sed "s|$PWD/||"
} | tee evidence/randomness.txt
base=$(git log --format=%h --grep="for issue #306" -1)
{ git diff --stat "$base" -- crates/snow; git diff "$base" -- crates/snow; } | tee evidence/snow_diff.txt
