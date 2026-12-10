#!/usr/bin/env bash
# PROTOTYPE. The two checks against other implementations. Everything fetched stays under
# target/: a Go toolchain (checked against its SHA-256), a branch of flynn/noise with IKhfs and
# libp2p's XXhfs vectors, both at pinned commits.
set -euo pipefail
cd "$(dirname "$0")"
dir=$PWD/target/interop
mkdir -p "$dir"

go_version=go1.27.5
case $(uname -m) in
  aarch64) arch=arm64 sha=6646f0fca41f88090aef3ebbfc2b93a80b33c329f16f8a140302809eea0ebbdb ;;
  *) echo "no pinned Go for $(uname -m): set GO=<path to go 1.24 or later>" >&2; arch= ;;
esac
if [ -z "${GO:-}" ]; then
  [ -n "$arch" ]
  if [ ! -x "$dir/go/bin/go" ]; then
    curl -sSfL -o "$dir/go.tar.gz" "https://go.dev/dl/$go_version.linux-$arch.tar.gz"
    echo "$sha  $dir/go.tar.gz" | sha256sum -c -
    tar -C "$dir" -xzf "$dir/go.tar.gz"
  fi
  GO=$dir/go/bin/go
fi

fetch() { # folder, repository, commit
  if [ ! -d "$dir/$1" ]; then
    git init -q "$dir/$1"
    git -C "$dir/$1" fetch -q --depth 1 "$2" "$3"
    git -C "$dir/$1" checkout -q FETCH_HEAD
  fi
  echo "$1: $2 at $(git -C "$dir/$1" rev-parse HEAD)"
}
fetch flynn-ikhfs https://github.com/NLipatov/noise 51551ab945a68f16a213449aae87f25855f3f3d7
fetch pq-noise-artifacts https://github.com/paschal533/pq-noise-artifacts 197ea3fb4e6e0400c311fe2dc5d6d0f5c3467148

(
  cd interop/go
  export GOTOOLCHAIN=local CGO_ENABLED=0 GOPATH=$dir/gopath GOCACHE=$dir/gocache XDG_CONFIG_HOME=$dir/config
  "$GO" version
  "$GO" build -o "$dir/go-peer" .
)

GO_PEER=$dir/go-peer VECTORS=$dir/pq-noise-artifacts/vectors/pqc-test-vectors.json \
  cargo test -q -p hfs --test interop_go --test libp2p_vectors -- --ignored --nocapture --test-threads=1 2>"$dir/cargo.log" \
  || { cat "$dir/cargo.log"; exit 1; }
