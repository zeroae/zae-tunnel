#!/usr/bin/env bash
# Builds the Python package for this machine, a wheel made by maturin, and installs it
# into a folder of its own, in place of what it held, which a program then puts on
# Python's path. The examples' run does that with what the build hands it
# (.github/workflows/examples.yml). It takes the Python to build with, as
# scripts/python-venv.sh says.
#
#   scripts/build-python.sh <folder> [python]
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
folder="${1:?usage: scripts/build-python.sh <folder> [python]}"
source "$root/scripts/python-venv.sh"
venv="$root/target/python-build"

python_venv "$venv" "${2:-}"
"$venv_bin/maturin" build --release --locked \
  --manifest-path "$root/crates/zae-tunnel-python/Cargo.toml" --out "$venv/wheels"
# What an earlier build put there goes first: a wheel of another version has a
# dist-info folder of another name, which pip would leave beside the new one.
rm -rf "$folder"/zae_tunnel "$folder"/zae_tunnel-*.dist-info
"$venv_bin/python" -m pip install --quiet --disable-pip-version-check --no-deps --upgrade \
  --target "$folder" "$venv"/wheels/zae_tunnel-*.whl
