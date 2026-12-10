#!/usr/bin/env bash
# Puts the lanes board on this machine for the person who runs it, with no sudo:
#
#   - the lane workflow, into the workflows folder of the T3 home, as <workflow>.mjs;
#   - lanes.py, into ~/.local/share/<service>;
#   - a user service, <service>, that runs `lanes.py serve` and starts at login.
#
# <workflow>, <service> and the port are the plan's. The server reads the plan where
# it is, so an edit of the plan shows on the board with no new install.
#
#   install.sh [--plan FILE] [--project DIR] [--foresight DIR] [--no-service]
#   install.sh remove [--plan FILE]
#
#   --plan        the plan (default: docs/agents/lanes.json of the main checkout)
#   --project     the T3 project's folder (default: the plan's main checkout)
#   --foresight   the foresight checkout whose process files and scripts the lanes
#                 read (default: $FORESIGHT_HOME, else ~/ghq/github.com/zeroae/foresight)
#   --no-service  write the unit but neither enable nor start it
#
# Run it again after changing lanes.py or lane-workflow.mjs: the installed copies are
# what runs. T3_BIN, GH_BIN, T3CODE_HOME, XDG_DATA_HOME and XDG_CONFIG_HOME are read
# when set.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)

action=install
if [ "${1:-}" = remove ]; then
  action=remove
  shift
fi
plan="" project="" foresight="${FORESIGHT_HOME:-$HOME/ghq/github.com/zeroae/foresight}" service_on=1
while [ $# -gt 0 ]; do
  case $1 in
    --plan) plan=$2; shift 2 ;;
    --project) project=$2; shift 2 ;;
    --foresight) foresight=$2; shift 2 ;;
    --no-service) service_on=0; shift ;;
    *) echo "install.sh: unknown argument $1" >&2; exit 64 ;;
  esac
done

python=$(command -v python3) || { echo "python3 is not on the PATH" >&2; exit 1; }
# A worktree's project is its repository's main checkout, which outlives the worktree.
checkout=$(dirname "$(git -C "$here" rev-parse --path-format=absolute --git-common-dir)")
plan=$(realpath "${plan:-$checkout/docs/agents/lanes.json}")
project=${project:-$(dirname "$(git -C "$(dirname "$plan")" rev-parse --path-format=absolute --git-common-dir)")}
"$python" "$here/lanes.py" --plan "$plan" check >/dev/null

field() { "$python" -c 'import json,sys; print(json.load(open(sys.argv[1]))[sys.argv[2]])' "$plan" "$1"; }
workflow=$(field workflow)
service=$(field service)
port=$(field port)
home=${T3CODE_HOME:-$HOME/.t3}
share=${XDG_DATA_HOME:-$HOME/.local/share}/$service
unit=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/$service.service
has_systemd() { [ "$service_on" = 1 ] && command -v systemctl >/dev/null; }

if [ "$action" = remove ]; then
  if has_systemd; then systemctl --user disable --now "$service.service" 2>/dev/null || true; fi
  rm -f "$unit" "$home/workflows/$workflow.mjs"
  rm -rf "$share"
  if has_systemd; then systemctl --user daemon-reload; fi
  echo "removed $service and the workflow $workflow"
  exit 0
fi

t3=${T3_BIN:-$(command -v t3)} || { echo "t3 is not on the PATH" >&2; exit 1; }
gh=${GH_BIN:-$(command -v gh)} || { echo "gh is not on the PATH" >&2; exit 1; }
[ -d "$foresight" ] || { echo "no foresight checkout at $foresight: pass --foresight DIR" >&2; exit 1; }

mkdir -p "$home/workflows" "$share" "$(dirname "$unit")"
# The prototype's copy of the same workflow, which T3 would load beside this one.
rm -f "$home/workflows/$workflow.prototype.mjs"
"$python" - "$here/lane-workflow.mjs" "$home/workflows/$workflow.mjs" "$workflow" "$t3" "$foresight" <<'PY'
import sys
source, target, workflow, t3, foresight = sys.argv[1:]
text = open(source).read()
for mark, value in (("__WORKFLOW__", workflow), ("__T3_BIN__", t3), ("__FORESIGHT__", foresight)):
    assert mark in text, mark
    text = text.replace(mark, value)
open(target, "w").write(text)
PY
cp "$here/lanes.py" "$share/"
cat > "$unit" <<UNIT
[Unit]
Description=The lanes board of $(field repository)
After=t3code.service

[Service]
ExecStart=$python $share/lanes.py --plan $plan --project $project serve
Environment=T3_BIN=$t3
Environment=GH_BIN=$gh
Environment=T3CODE_HOME=$home
Restart=on-failure
RestartSec=5

[Install]
WantedBy=default.target
UNIT
if has_systemd; then
  systemctl --user daemon-reload
  systemctl --user enable --quiet "$service.service"
  systemctl --user restart "$service.service"
  echo "the lanes board is at http://127.0.0.1:$port/"
else
  echo "wrote $unit; the service was not started"
fi
