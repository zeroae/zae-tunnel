#!/usr/bin/env bash
# RustSec's own cargo-audit, prebuilt, at one version and checked by its digest, so the
# advisories' check needs no Rust toolchain (#241).
set -euo pipefail
version=0.23.0
arch=$(uname -m)
case "$arch" in
  aarch64) digest=00eff3158429b9629abe8748e971f29f99ee53d4cff54a25072cbb15167bdda8 ;;
  x86_64) digest=b77993532b253fcbf550996d7716465ec3d734d4e74e7f87bfb65a19add0fb59 ;;
  *) echo "Unsupported cargo-audit architecture: $arch" >&2; exit 1 ;;
esac
dir=$(mktemp -d)
cd "$dir"
name="cargo-audit-$arch-unknown-linux-gnu-v$version"
release="https://github.com/rustsec/rustsec/releases/download/cargo-audit/v$version"
curl -fsSL --retry 3 "$release/$name.tgz" -o cargo-audit.tgz
echo "$digest  cargo-audit.tgz" | sha256sum --check
tar -xzf cargo-audit.tgz --strip-components=1 "$name/cargo-audit"
echo "$dir" >> "$GITHUB_PATH"
