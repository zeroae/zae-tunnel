#!/usr/bin/env bash
# Builds the Python package for this machine, a wheel made by maturin, and installs it
# into a folder of its own, which a program then puts on Python's path. The examples'
# run does that with what the build hands it (.github/workflows/examples.yml). It takes
# the Python to build with: by default `python` on Windows and `python3` elsewhere.
#
#   scripts/build-python.sh <folder> [python]
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
folder="${1:?usage: scripts/build-python.sh <folder> [python]}"
default=python3
if [[ "${OS:-}" == Windows_NT ]]; then default=python; fi
python="${2:-$default}"
venv="$root/target/python-build"

"$python" -m venv --clear "$venv"
bin="$venv/bin"
if [[ -d "$venv/Scripts" ]]; then bin="$venv/Scripts"; fi
"$bin/python" -m pip install --quiet --disable-pip-version-check "maturin==1.12.3"
"$bin/maturin" build --release --locked \
  --manifest-path "$root/crates/zae-tunnel-python/Cargo.toml" --out "$venv/wheels"
"$bin/python" -m pip install --quiet --disable-pip-version-check --no-deps \
  --target "$folder" "$venv"/wheels/zae_tunnel-*.whl
