#!/usr/bin/env bash
# PROTOTYPE. The size of the client's WebAssembly after wasm-bindgen, raw and gzip -9, with
# and without wasm-opt -Os: the first prototype's script and settings.
set -euo pipefail
cd "$(dirname "$0")"
tools=$PWD/.tools/bin
out=$PWD/target/sizes
first=$PWD/../hybrid-key-exchange
mkdir -p "$out"

row() { # name, the workspace's folder, its target folder
  local name=$1 dir=$2 target=$3
  (cd "$dir" && CARGO_TARGET_DIR=$target cargo build -q --release --target wasm32-unknown-unknown -p client)
  "$tools/wasm-bindgen" --target web --out-dir "$out/$name" "$target/wasm32-unknown-unknown/release/client.wasm"
  local f=$out/$name/client_bg.wasm
  "$tools/wasm-opt" -Os --all-features -o "$out/$name/opt.wasm" "$f"
  printf '%-52s %8d %8d %8d %8d\n' "$name" "$(stat -c%s "$f")" "$(gzip -9nc "$f" | wc -c)" \
    "$(stat -c%s "$out/$name/opt.wasm")" "$(gzip -9nc "$out/$name/opt.wasm" | wc -c)"
}

printf '%-52s %8s %8s %8s %8s\n' build raw gzip -Os "-Os gzip"
# (a) is the first prototype's own build of today's client, from its source and lock file.
row a-today-snow-0.10.3-unmodified "$first/sizes/today" "$PWD/target/today"
row b-hfs-patched-snow-both-protocols . "$PWD/target"
row b2-hfs-unmodified-snow-both-protocols sizes/unmodified "$PWD/target/unmodified"
echo
echo "the first prototype's rows, from its evidence/sizes.txt:"
grep -v '^build' "$first/evidence/sizes.txt" | sed 's/^/  /'
