#!/usr/bin/env bash
# Checks that a release's tag is `v` and the version the root Cargo.toml declares, the
# one version of everything, and gives that version to the release's other jobs. Any
# other tag stops the release before anything is built (#91).
#
#   scripts/ci/release-version.sh <tag>
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
tag="${1:?usage: scripts/ci/release-version.sh <tag>}"
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$root/Cargo.toml" | head -n 1)"

if [[ "$tag" != "v$version" ]]; then
  echo "::error::The tag $tag is not v$version, the version Cargo.toml declares. Change the version, or push the tag v$version."
  exit 1
fi
echo "version=$version" >>"$GITHUB_OUTPUT"
