#!/usr/bin/env bash
# Packs each crate that goes to crates.io and builds each from its packed archive, as the
# registry would receive it, with no registry and no token, then keeps the archives in a
# folder for the release's later jobs (.github/workflows/release-build.yml). Cargo packs
# the crates of the workspace together and builds them against each other's archives
# (#257, SA11), so a crate that asks for another at exactly the declared version builds
# before either is published. A crate that does not build from its archive stops it, and
# nothing is kept.
#
#   scripts/ci/release-crates.sh <folder>
#
# It needs jq.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
folder="${1:?usage: scripts/ci/release-crates.sh <folder>}"

metadata="$(cargo metadata --format-version 1 --no-deps --locked --manifest-path "$root/Cargo.toml")"
# The members that may be published, each by its name and version; `publish = false`
# reads as an empty list.
mapfile -t published < <(jq -r '.packages[] | select(.publish != []) | "\(.name) \(.version)"' <<<"$metadata")
packages=()
for crate in "${published[@]}"; do packages+=("--package=${crate% *}"); done
target="$(jq -r .target_directory <<<"$metadata")"

# Cargo builds each archive against the others as crates of a registry, which it takes
# never to change: what an earlier run unpacked and built of a crate at the same version
# would stand in for the crate as it is now. So that goes first, in a target folder of the
# check's own, which keeps the build of everything else.
built="$target/release-crates"
rm -rf "$built/package"
for crate in "${published[@]}"; do
  rm -rf "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/"${crate% *}-${crate#* }"
  rm -rf "$built"/debug/.fingerprint/"${crate% *}"-*
done
cargo package --locked --manifest-path "$root/Cargo.toml" --target-dir "$built" "${packages[@]}"

mkdir -p "$folder"
for crate in "${published[@]}"; do
  cp "$built/package/${crate% *}-${crate#* }.crate" "$folder/"
done
