#!/usr/bin/env bash
# PROTOTYPE, throwaway. Installs the lane workflow into this machine's T3 home and
# writes the lane graph with the workflow's hook URL in it.
#
#   prototypes/lane-launch/run.sh <output.html>
#
# The output holds the hook's secret. Write it outside the repository.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${1:?where to write the page, outside the repository}
home=${T3CODE_HOME:-$HOME/.t3}
cp "$here/zae-tunnel-lane.prototype.mjs" "$home/workflows/"
origin=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["origin"])' "$home/userdata/server-runtime.json")
path=""
for _ in 1 2 3 4 5; do
  path=$(t3 workflow hooks --json | python3 -c 'import json,sys
hooks=json.load(sys.stdin)
hooks=hooks if isinstance(hooks,list) else hooks.get("hooks",[])
print(next((h["path"] for h in hooks if h["workflow"]=="zae-tunnel-lane"), ""))')
  [ -n "$path" ] && break
  sleep 2
done
[ -n "$path" ] || { echo "T3 has not loaded the workflow: is Settings > Labs > Workflows on?" >&2; exit 1; }
python3 - "$here/lanes.template.html" "$out" "$origin$path" <<'PY'
import sys
template, out, url = sys.argv[1:]
open(out, "w").write(open(template).read().replace("__HOOK_URL__", url))
PY
echo "wrote $out"
