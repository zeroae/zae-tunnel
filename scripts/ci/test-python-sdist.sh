#!/usr/bin/env bash
# Builds a wheel of the Python package from its source distribution alone, as pip does
# where no wheel fits a machine and a packager such as conda-forge does from PyPI's
# source: in a folder outside the checkout, by pip, with the maturin that the source
# distribution's pyproject.toml asks for, the Rust toolchain that rust-toolchain.toml
# names, and nothing else of the repository. Cargo builds with --locked, so the wheel is
# built from the crates the source distribution's lock file names and no others. Then
# the package's tests run against that wheel (scripts/test-python.sh). #257, decision 9.
#
#   scripts/ci/test-python-sdist.sh <sdist> [python]
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
given="${1:?usage: scripts/ci/test-python-sdist.sh <sdist> [python]}"
sdist="$(cd "$(dirname "$given")" && pwd)/$(basename "$given")"
toolchain="$(sed -n 's/^channel = "\(.*\)"$/\1/p' "$root/rust-toolchain.toml")"
source "$root/scripts/python-venv.sh"

outside="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/zae-tunnel-sdist-XXXXXX")"
trap 'rm -rf "$outside"' EXIT
outside="$(cd "$outside" && pwd)"
if [[ "$outside/" == "$root/"* ]]; then
  echo "::error::$outside is inside the checkout, where the build could read what the source distribution does not hold."
  exit 1
fi
cp "$sdist" "$outside/"
python_venv "$outside/venv" "${2:-}"

# rustup takes the pinned toolchain only below rust-toolchain.toml, which is not here.
(
  cd "$outside"
  RUSTUP_TOOLCHAIN="$toolchain" MATURIN_PEP517_ARGS=--locked \
    "$venv_bin/python" -m pip wheel --quiet --disable-pip-version-check --no-deps \
    --wheel-dir wheels "$(basename "$sdist")"
)
ZAE_TUNNEL_WHEEL="$(echo "$outside"/wheels/zae_tunnel-*.whl)" "$root/scripts/test-python.sh" "${2:-}"
