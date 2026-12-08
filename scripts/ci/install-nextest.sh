#!/usr/bin/env bash
# The producer and workers use the same prebuilt runner, including workers without Cargo.
set -euo pipefail
version=0.9.152
arch=$(uname -m)
case "$arch" in
  aarch64) digest=f168dbfe9c9c3a4b247cf10d9c260f3dac90a1373f5c4b1bfd3b0b8ac8d77095 ;;
  x86_64) digest=521c5f790ed07ee69d0a88403d9d86a8c8ab27977f12fc73f22aa4e7e14a0f71 ;;
  *) echo "Unsupported nextest architecture: $arch" >&2; exit 1 ;;
esac
dir=$(mktemp -d)
cd "$dir"
release="https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-$version"
curl -fsSL --retry 3 "$release/cargo-nextest-$version-$arch-unknown-linux-musl.tar.gz" -o nextest.tar.gz
echo "$digest  nextest.tar.gz" | sha256sum --check --status
tar -xzf nextest.tar.gz cargo-nextest
echo "$dir" >> "$GITHUB_PATH"
