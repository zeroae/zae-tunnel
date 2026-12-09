#!/usr/bin/env bash
# Checks the Python package's wheels and source distribution as PyPI would take them,
# before anything is uploaded (#257, decision 9): each wheel's platform tag is one PyPI
# takes, a Linux wheel's manylinux (scripts/ci/check_wheel_tags.py), and the metadata of
# each file passes the check that Python's own packaging tools give before an upload,
# twine's, strictly.
#
#   scripts/ci/check-python-dist.sh <file>...
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
if [[ $# -eq 0 ]]; then
  echo "usage: scripts/ci/check-python-dist.sh <file>..." >&2
  exit 2
fi
source "$root/scripts/python-venv.sh"

python_venv "$root/target/python-check"
"$venv_bin/python" -m pip install --quiet --disable-pip-version-check --require-hashes --only-binary :all: -r "$root/scripts/ci/twine.txt"
"$venv_bin/python" -I "$root/scripts/ci/check_wheel_tags.py" "$@"
"$venv_bin/python" -m twine check --strict "$@"
