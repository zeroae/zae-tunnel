#!/usr/bin/env bash
# Runs the versioning script, scripts/version_handbook.py, through a sequence of
# releases on a throwaway repository (scripts/test_version_handbook.py). It pushes
# only to that repository's origin, a folder it throws away. It runs from the
# handbook's virtual environment (scripts/handbook-venv.sh), made with the Python
# given, by default `python3`.
#
#   scripts/test-handbook-versions.sh [python]
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
venv="$root/target/handbook/venv"

"$root/scripts/handbook-venv.sh" "$@"
"$venv/bin/python" "$root/scripts/test_version_handbook.py"
