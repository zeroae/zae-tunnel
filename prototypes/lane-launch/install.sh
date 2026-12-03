#!/usr/bin/env bash
# PROTOTYPE, throwaway. Puts the lane graph on this machine and keeps it up:
#
#   - the lane workflow, into the workflows folder of the T3 home;
#   - serve.py and lanes.json, into ~/.local/share/zae-tunnel-lanes;
#   - a user service, zae-tunnel-lanes, that runs serve.py and starts at login.
#
#   prototypes/lane-launch/install.sh            install or update, and restart the page
#   prototypes/lane-launch/install.sh remove     take all three away
#
# Run it again after changing any of the files: the installed copies are what runs.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
home=${T3CODE_HOME:-$HOME/.t3}
share=$HOME/.local/share/zae-tunnel-lanes
unit=$HOME/.config/systemd/user/zae-tunnel-lanes.service

if [ "${1:-}" = remove ]; then
  systemctl --user disable --now zae-tunnel-lanes.service 2>/dev/null || true
  rm -f "$unit" "$home/workflows/zae-tunnel-lane.prototype.mjs"
  rm -rf "$share"
  systemctl --user daemon-reload
  echo "removed"
  exit 0
fi

t3=$(command -v t3) || { echo "t3 is not on the PATH" >&2; exit 1; }
gh=$(command -v gh) || { echo "gh is not on the PATH" >&2; exit 1; }
python=$(command -v python3) || { echo "python3 is not on the PATH" >&2; exit 1; }

cp "$here/zae-tunnel-lane.prototype.mjs" "$home/workflows/"
mkdir -p "$share" "$(dirname "$unit")"
cp "$here/serve.py" "$here/lanes.json" "$share/"
cat > "$unit" <<UNIT
[Unit]
Description=Lane graph of a zae-tunnel spec (prototype)
After=t3code.service

[Service]
ExecStart=$python $share/serve.py
Environment=T3_BIN=$t3
Environment=GH_BIN=$gh
Environment=T3CODE_HOME=$home
Restart=on-failure
RestartSec=5

[Install]
WantedBy=default.target
UNIT
systemctl --user daemon-reload
systemctl --user enable --quiet zae-tunnel-lanes.service
systemctl --user restart zae-tunnel-lanes.service
port=$("$python" -c 'import json,sys; print(json.load(open(sys.argv[1]))["port"])' "$share/lanes.json")
echo "the lane graph is at http://127.0.0.1:$port/"
