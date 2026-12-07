#!/usr/bin/env bash
# Runs the versioning script, scripts/version_handbook.py, through a sequence of
# releases on a throwaway repository (scripts/test_version_handbook.py). It pushes
# only to that repository's origin, a folder it throws away. The pins of
# requirements-docs.txt go in the handbook's virtual environment, target/handbook/venv,
# made with the Python given, by default `python3`, as scripts/build-handbook.sh does.
#
#   scripts/test-handbook-versions.sh [python]
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
venv="$root/target/handbook/venv"

if [[ ! -x "$venv/bin/python" ]]; then
  "${1:-python3}" -m venv "$venv"
fi
"$venv/bin/python" -m pip install --quiet --disable-pip-version-check \
  -r "$root/requirements-docs.txt"
"$venv/bin/python" "$root/scripts/test_version_handbook.py"
