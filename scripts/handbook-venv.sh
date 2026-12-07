#!/usr/bin/env bash
# Makes the handbook's virtual environment, target/handbook/venv, with the Python given,
# by default `python3`, and installs the pins of requirements-docs.txt in it. The build
# (scripts/build-handbook.sh) and the versioning's test (scripts/test-handbook-versions.sh)
# run from it.
#
#   scripts/handbook-venv.sh [python]
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
venv="$root/target/handbook/venv"

if [[ ! -x "$venv/bin/python" ]]; then
  "${1:-python3}" -m venv "$venv"
fi
"$venv/bin/python" -m pip install --quiet --disable-pip-version-check \
  -r "$root/requirements-docs.txt"
