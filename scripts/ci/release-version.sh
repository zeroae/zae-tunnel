#!/usr/bin/env bash
# Checks that a release's tag is `v` and the version the root Cargo.toml declares, the
# one version of everything, and gives that version to the release's other jobs. Any
# other tag stops the release before anything is built (#91).
#
# A pre-release is named `-alpha.N`, `-beta.N` or `-rc.N`, which semantic versioning and
# Python's version scheme both read as a pre-release, so that every registry takes it as
# one and the Python package carries the same version in Python's spelling, `aN`, `bN`
# or `rcN` (#257, decision 10). Any other name, and build metadata, stop the release too.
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
number='(0|[1-9][0-9]*)'
if [[ ! "$version" =~ ^$number\.$number\.$number(-(alpha|beta|rc)\.$number)?$ ]]; then
  echo "::error::The version $version is not a release, nor a pre-release named -alpha.N, -beta.N or -rc.N, which every registry reads as one. Change the version in Cargo.toml."
  exit 1
fi
echo "version=$version" >>"$GITHUB_OUTPUT"
