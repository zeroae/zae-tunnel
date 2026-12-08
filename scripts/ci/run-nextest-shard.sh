#!/usr/bin/env bash
set -euo pipefail
# Tests embed the producer's checkout, child binary and temporary directory paths.
[[ "$PWD" == "$BUILD_ROOT" ]]
echo "$EXPECTED_SHA256  rust-tests.tar.zst" | sha256sum --check
mkdir -p target/tmp
cargo-nextest nextest run --archive-file rust-tests.tar.zst --extract-to . --extract-overwrite --partition "$PARTITION"
