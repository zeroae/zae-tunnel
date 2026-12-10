#!/usr/bin/env bash
# PROTOTYPE. The size of the client's WebAssembly after wasm-bindgen, raw and gzip -9,
# with and without wasm-opt -Os.
set -euo pipefail
cd "$(dirname "$0")"
tools=$PWD/.tools/bin
out=$PWD/target/sizes
mkdir -p "$out"
# The comparison builds are workspaces of their own. Today's starts from this one's lock file so
# that what they share is at the same versions; clatter's resolves on its own, since its
# ml-kem 0.2 does not compile beside that lock's kem 0.3.
[ -f sizes/today/Cargo.lock ] || cp Cargo.lock sizes/today/Cargo.lock

row() { # name, cargo's arguments
  local name=$1 dir=$2
  shift 2
  (cd "$dir" && cargo build -q --release --target wasm32-unknown-unknown -p client "$@")
  "$tools/wasm-bindgen" --target web --out-dir "$out/$name" "$dir/${TARGET_DIR:-target}/wasm32-unknown-unknown/release/client.wasm"
  local f=$out/$name/client_bg.wasm
  "$tools/wasm-opt" -Os --all-features -o "$out/$name/opt.wasm" "$f"
  printf '%-48s %8d %8d %8d %8d\n' "$name" "$(stat -c%s "$f")" "$(gzip -9nc "$f" | wc -c)" \
    "$(stat -c%s "$out/$name/opt.wasm")" "$(gzip -9nc "$out/$name/opt.wasm" | wc -c)"
}

printf '%-48s %8s %8s %8s %8s\n' build raw gzip -Os "-Os gzip"
row a-today-snow-0.10.3-unmodified sizes/today
row a2-extended-snow-hybrid-feature-off . --no-default-features
row b-extended-snow-both-protocols .
row c-clatter-alone-hybrid-only sizes/clatter
row d-snow-0.10.3-unmodified-and-clatter-beside-it sizes/both
