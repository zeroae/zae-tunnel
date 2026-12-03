#!/usr/bin/env bash
# Installs the toolchain rust-toolchain.toml names, and rustup first where the
# runner has none (zeroae/ci-runner's image).
set -euo pipefail

if ! command -v rustup >/dev/null; then
  curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs |
    sh -s -- -y --profile minimal --default-toolchain none --no-modify-path
  export PATH="$HOME/.cargo/bin:$PATH"
  echo "$HOME/.cargo/bin" >>"$GITHUB_PATH"
fi
rustup toolchain install
