#!/usr/bin/env bash
# Builds the handbook strictly (ADR-0001-008), into target/handbook/site: a page left out
# of the navigation, a link to a page that is not there, an anchor that is not there,
# a link from the site's root and a link into a folder the site leaves out each fail
# it, as mkdocs.yml asks. It runs from the handbook's virtual environment
# (scripts/handbook-venv.sh), made with the Python given, by default `python3`.
#
#   scripts/build-handbook.sh [python]
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
venv="$root/target/handbook/venv"

"$root/scripts/handbook-venv.sh" "$@"
"$venv/bin/python" -m mkdocs build --strict \
  --config-file "$root/mkdocs.yml" --site-dir "$root/target/handbook/site"
