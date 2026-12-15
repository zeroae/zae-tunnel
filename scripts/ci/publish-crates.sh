#!/usr/bin/env bash
# Publishes the crates to crates.io, in the order given, from the release's crates.io job
# (.github/workflows/release.yml), with the token in CARGO_REGISTRY_TOKEN that crates.io
# gave the job for the identity GitHub gave it (ADR-0001-010).
#
#   scripts/ci/publish-crates.sh <folder> <crate>...
#
# <folder> holds the archives that the release build packed and built each crate from
# (scripts/ci/release-crates.sh). `cargo publish` packs a crate again, so this packs them
# first, with no build, so that no build script runs beside the token, and publishes none
# unless every crate's packed contents are those of its archive (#257, decision 16). One
# `cargo publish` uploads them all, packed together as they were packed for that check,
# each after what it is built on, once crates.io serves that.
#
# It needs curl, jq, tar and diff.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
CRATES_IO="https://crates.io"
# crates.io's data access policy asks a client to name itself.
AGENT="zae-tunnel-release (https://github.com/zeroae/zae-tunnel)"
folder="$(cd "${1:?usage: scripts/ci/publish-crates.sh <folder> <crate>...}" && pwd)"
shift
(($#)) || { echo "usage: scripts/ci/publish-crates.sh <folder> <crate>..." >&2; exit 2; }

metadata="$(cargo metadata --format-version 1 --no-deps --locked --manifest-path "$root/Cargo.toml")"
target="$(jq -r .target_directory <<<"$metadata")/publish-crates"
declared() { jq -r --arg name "$1" '.packages[] | select(.name == $name) | .version' <<<"$metadata"; }

packages=()
for crate in "$@"; do packages+=("--package=$crate"); done
rm -rf "$target/package"
cargo package --no-verify --locked --manifest-path "$root/Cargo.toml" --target-dir "$target" "${packages[@]}"

# The contents of each, unpacked, beside those of its archive; a .crate's bytes depend on
# its compression, which says nothing of what is in it.
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
differ=0
for crate in "$@"; do
  file="$crate-$(declared "$crate").crate"
  mkdir -p "$work/packed" "$work/built"
  tar -xzf "$target/package/$file" -C "$work/packed"
  if [[ ! -f "$folder/$file" ]]; then
    echo "::error::The release build packed no $file." >&2
    differ=1
    continue
  fi
  tar -xzf "$folder/$file" -C "$work/built"
  if ! diff -r "$work/built/${file%.crate}" "$work/packed/${file%.crate}" >&2; then
    echo "::error::$file packs other contents than the release build packed and built." >&2
    differ=1
  fi
done
((differ == 0)) || exit 1

# Run again after it stopped partway, each crate that crates.io has at this version is
# skipped, since a registry refuses a version twice, and the rest are published.
missing=()
for crate in "$@"; do
  version="$(declared "$crate")"
  status="$(curl -sS -o /dev/null -w '%{http_code}' -A "$AGENT" "$CRATES_IO/api/v1/crates/$crate/$version")"
  case "$status" in
    200) echo "$crate $version is on crates.io already." ;;
    404) missing+=("--package=$crate") ;;
    *)
      echo "::error::crates.io answered $status when asked for $crate $version." >&2
      exit 1
      ;;
  esac
done
((${#missing[@]} == 0)) || cargo publish --no-verify --locked --manifest-path "$root/Cargo.toml" "${missing[@]}"
