#!/usr/bin/env bash
# PROTOTYPE. wasm sizes (after wasm-bindgen), raw and gzip -9, for: the existing core's own shim; and ours with features off/on. wasm-opt -Os if .tools/bin/wasm-opt exists.
set -euo pipefail; cd "$(dirname "$0")"; export CARGO_BUILD_JOBS=2
row() { local f=$1; printf "%-34s raw %7d  gzip %7d" "$2" "$(stat -c%s "$f")" "$(gzip -9c "$f" | wc -c)"
  if [ -x .tools/bin/wasm-opt ]; then .tools/bin/wasm-opt -Os --all-features -o /tmp/zt-opt.wasm "$f"; printf "   | -Os raw %7d gzip %7d" "$(stat -c%s /tmp/zt-opt.wasm)" "$(gzip -9c /tmp/zt-opt.wasm | wc -c)"; fi; echo; }
(cd ../wasm-core && nice -n 19 cargo build --release -p zt-wasm --target wasm32-unknown-unknown -q && ../noise-channel/.tools/bin/wasm-bindgen --target web --out-dir /tmp/zt-base target/wasm32-unknown-unknown/release/zt_wasm.wasm)
row /tmp/zt-base/zt_wasm_bg.wasm "existing core (wasm-core shim)"
for v in "none:--no-default-features" "noise:--no-default-features --features noise" "noise+jwt:"; do
  nice -n 19 cargo build --release -p zt-nwasm --target wasm32-unknown-unknown -q ${v#*:}
  .tools/bin/wasm-bindgen --target web --out-dir /tmp/zt-v target/wasm32-unknown-unknown/release/zt_nwasm.wasm; row /tmp/zt-v/zt_nwasm_bg.wasm "ours: ${v%%:*}"
done
