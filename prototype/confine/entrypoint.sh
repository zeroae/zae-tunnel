#!/bin/sh
# Runs as whatever user docker starts it as (--user). Never uses sudo.
# env: ENFORCE_ROOT_OWNERSHIP=false  -> write that agent setting (needs write access to /etc/amazon/ssm)
#      SSM_ACTIVATION_CODE/ID        -> register on first start (registration lives in the state volume)
#      APP_PORTS (default "8080")    -> test apps on 127.0.0.1
set -u
echo "entrypoint: uid=$(id -u) gid=$(id -g) groups=$(id -G) home=$HOME"
if [ "${ENFORCE_ROOT_OWNERSHIP:-}" = "false" ]; then
  python3 - <<'PY'
import json,os
p="/etc/amazon/ssm/amazon-ssm-agent.json"
t="/etc/amazon/ssm/amazon-ssm-agent.json.template"
c=json.load(open(p if os.path.exists(p) else t))
c.setdefault("Agent",{})["EnforceWorkspaceRootOwnership"]=False
json.dump(c,open(p,"w"),indent=2)
print("wrote",p)
PY
fi
if [ ! -s /var/lib/amazon/ssm/registration ]; then
  : "${SSM_ACTIVATION_CODE:?not registered yet}" "${SSM_ACTIVATION_ID:?not registered yet}"
  amazon-ssm-agent -register -y -code "$SSM_ACTIVATION_CODE" -id "$SSM_ACTIVATION_ID" -region "${AWS_REGION:-us-east-1}" || echo "REGISTER FAILED rc=$?"
fi
mkdir -p "$HOME/app" 2>/dev/null
for p in ${APP_PORTS:-8080}; do
  d="$HOME/app$p"; mkdir -p "$d"; echo "confine app on $p at $(hostname)" > "$d/index.html"
  (cd "$d" && python3 -m http.server "$p" --bind 127.0.0.1 >/tmp/app$p.log 2>&1 &)
done
exec amazon-ssm-agent
