#!/usr/bin/env bash
# The Python package's tests (crates/zae-tunnel-python/tests), under unittest. It builds
# the package's wheel with maturin and installs it into a virtual environment of its own,
# in target/python, for the tests to read and to run, and builds the stand-in for a
# deployment and a device that the tests run against (crates/zae-tunnel/examples/stand_in.rs).
# It takes the Python to build the environment with, as scripts/python-venv.sh says.
# Given a wheel in ZAE_TUNNEL_WHEEL, it tests that one and builds none, as the release
# build tests the wheel it builds from the source distribution (scripts/ci/test-python-sdist.sh).
#
#   [ZAE_TUNNEL_WHEEL=<wheel>] scripts/test-python.sh [python]
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
source "$root/scripts/python-venv.sh"
venv="$root/target/python"

python_venv "$venv" "${1:-}"
# What a checkout holds once the package has run from python/: the build leaves it
# out, as tests/test_wheel.py checks.
"$venv_bin/python" -m compileall -q "$root/crates/zae-tunnel-python/python"
wheel="${ZAE_TUNNEL_WHEEL:-}"
if [[ -z "$wheel" ]]; then
  "$venv_bin/maturin" build --quiet --locked \
    --manifest-path "$root/crates/zae-tunnel-python/Cargo.toml" --out "$venv/wheels"
  wheel="$(echo "$venv"/wheels/zae_tunnel-*.whl)"
fi
"$venv_bin/python" -m pip install --quiet --disable-pip-version-check --no-deps "$wheel"
cargo build --quiet --locked -p zae-tunnel --example stand_in

exe=""
if [[ -f "$root/target/debug/examples/stand_in.exe" ]]; then exe=.exe; fi
cd "$root/crates/zae-tunnel-python/tests"
ZAE_TUNNEL_WHEEL="$wheel" ZAE_TUNNEL_STAND_IN="$root/target/debug/examples/stand_in$exe" \
  "$venv_bin/python" -m unittest --verbose
