#!/usr/bin/env bash
# Checks that every tool a CI job relies on is on PATH, and prints each one's
# version. Names every missing tool, then fails if any is missing.
#
#   scripts/check-toolset.sh git curl tar
set -uo pipefail

missing=()
for tool in "$@"; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    missing+=("$tool")
    continue
  fi
  printf '%-8s %s\n' "$tool" "$("$tool" --version 2>&1 | head -n 1)"
done

if ((${#missing[@]})); then
  echo "missing tools: ${missing[*]}" >&2
  exit 1
fi
