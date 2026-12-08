#!/usr/bin/env bash
# Builds a release's program and Python wheel for one platform, on a machine of that
# platform, into a folder for the GitHub release (.github/workflows/release-build.yml):
#
#   zae-tunnel-<version>-<target>.tar.gz   the program and the licence; a .zip on Windows,
#                                          since a file downloaded from a release keeps no
#                                          mode, and an archive keeps the program's
#   zae_tunnel-<version>-cp310-abi3-<platform>.whl
#                                          the Python package, as maturin names it: one for
#                                          each platform, by Python's stable ABI
#
# The version is the one the root Cargo.toml declares, which the release checks its tag
# against (scripts/ci/release-version.sh).
#
#   scripts/ci/release-program.sh <target> <folder>
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
target="${1:?usage: scripts/ci/release-program.sh <target> <folder>}"
folder="${2:?usage: scripts/ci/release-program.sh <target> <folder>}"
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$root/Cargo.toml" | head -n 1)"
name="zae-tunnel-$version-$target"
exe=""
if [[ "$target" == *-windows-* ]]; then exe=.exe; fi
source "$root/scripts/python-venv.sh"

cargo build --release --locked --manifest-path "$root/Cargo.toml" -p zae-tunnel --target "$target"
python_venv "$root/target/python-release"

mkdir -p "$folder"
folder="$(cd "$folder" && pwd)"
cd "$folder"
# Relative names alone, which Windows' own Python reads as Git's bash wrote them.
rm -rf "$name"
mkdir "$name"
cp "$root/target/$target/release/zae-tunnel$exe" "$root/LICENSE" "$name/"
if [[ -n "$exe" ]]; then
  "$venv_bin/python" -m zipfile -c "$name.zip" "$name"
else
  tar -czf "$name.tar.gz" "$name"
fi
rm -rf "$name"

# From the repository, since rustup takes the pinned toolchain only below
# rust-toolchain.toml, and a runner has no default one to fall back on.
cd "$root"
"$venv_bin/maturin" build --release --locked --target "$target" \
  --manifest-path crates/zae-tunnel-python/Cargo.toml --out "$folder"
