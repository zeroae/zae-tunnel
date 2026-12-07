#!/usr/bin/env bash
# Builds the handbook strictly (ADR 0008), into target/handbook/site: a page left out
# of the navigation, a link to a page that is not there, an anchor that is not there
# and a link into a folder the site leaves out each fail it, as mkdocs.yml asks. The
# pins of requirements-docs.txt go in a virtual environment of its own,
# target/handbook/venv, made with the Python given, by default `python3`.
#
#   scripts/build-handbook.sh [python]
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
venv="$root/target/handbook/venv"

if [[ ! -x "$venv/bin/python" ]]; then
  "${1:-python3}" -m venv "$venv"
fi
"$venv/bin/python" -m pip install --quiet --disable-pip-version-check \
  -r "$root/requirements-docs.txt"
"$venv/bin/python" -m mkdocs build --strict \
  --config-file "$root/mkdocs.yml" --site-dir "$root/target/handbook/site"
