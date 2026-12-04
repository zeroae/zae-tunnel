#!/usr/bin/env bash
# The Python package's tests (crates/zae-tunnel-python/tests), under unittest. It builds
# the package with maturin into a virtual environment of its own, in target/python, and
# the stand-in for a deployment and a box that the tests run against
# (crates/zae-tunnel/examples/stand_in.rs). It takes the Python to build the environment
# with, as scripts/python-venv.sh says.
#
#   scripts/test-python.sh [python]
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
source "$root/scripts/python-venv.sh"
venv="$root/target/python"

python_venv "$venv" "${1:-}"
VIRTUAL_ENV="$venv" "$venv_bin/maturin" develop --quiet --locked \
  --manifest-path "$root/crates/zae-tunnel-python/Cargo.toml"
cargo build --quiet --locked -p zae-tunnel --example stand_in

exe=""
if [[ -f "$root/target/debug/examples/stand_in.exe" ]]; then exe=.exe; fi
cd "$root/crates/zae-tunnel-python/tests"
ZAE_TUNNEL_STAND_IN="$root/target/debug/examples/stand_in$exe" \
  "$venv_bin/python" -m unittest --verbose
