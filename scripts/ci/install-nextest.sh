#!/usr/bin/env bash
# The producer and workers use the same prebuilt runner, including workers without Cargo.
# Windows and macOS runners get their own build of the same version, from bash: Git's on
# Windows, which has no unzip, so Python unpacks the archive there.
set -euo pipefail
version=0.9.152
case "$(uname -s)-$(uname -m)" in
  Linux-aarch64)
    target=aarch64-unknown-linux-musl ext=tar.gz
    digest=f168dbfe9c9c3a4b247cf10d9c260f3dac90a1373f5c4b1bfd3b0b8ac8d77095 ;;
  Linux-x86_64)
    target=x86_64-unknown-linux-musl ext=tar.gz
    digest=521c5f790ed07ee69d0a88403d9d86a8c8ab27977f12fc73f22aa4e7e14a0f71 ;;
  Darwin-*)
    target=universal-apple-darwin ext=tar.gz
    digest=2fadf57df4243e691f088ee3bff4f4ab9af16da0c95a1db84b5cb1685e098a76 ;;
  MINGW*-x86_64 | MSYS*-x86_64)
    target=x86_64-pc-windows-msvc ext=zip
    digest=cc6bf4b6a7ac18e462cd6c9bae67e26921b888249c2988c6acabf3df387ed9d6 ;;
  *) echo "Unsupported nextest platform: $(uname -s) $(uname -m)" >&2; exit 1 ;;
esac
# macOS has a sha256sum of its own that takes no --check: its shasum does.
if [ "$(uname -s)" = Darwin ]; then
  check() { echo "$1  $2" | shasum -a 256 --check; }
else
  check() { echo "$1  $2" | sha256sum --check; }
fi
dir=$(mktemp -d)
cd "$dir"
release="https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-$version"
curl -fsSL --retry 3 "$release/cargo-nextest-$version-$target.$ext" -o "nextest.$ext"
check "$digest" "nextest.$ext"
if [ "$ext" = zip ]; then
  python -I -m zipfile -e nextest.zip .
  # GITHUB_PATH takes a path the runner can read, not Git's /tmp/....
  dir=$(cygpath -w "$dir")
else
  tar -xzf nextest.tar.gz cargo-nextest
fi
echo "$dir" >> "$GITHUB_PATH"
