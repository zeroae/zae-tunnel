#!/usr/bin/env bash
# PROTOTYPE #479: builds and runs the device container. usage: device.sh build|start|stop
set -euo pipefail
H=$(cd "$(dirname "$0")/.." && pwd); R=$(cd "$H/../.." && pwd); C=$H/work/dev
case $1 in
build)
  rm -rf "$C"; mkdir -p "$C/bin" "$C/probe/node_modules" "$C/t3"
  cp "$R/target/release/zae-tunnel" "$R/target/release/zae-tunnel-test-app" "$C/bin/"
  cp "$H/device/probe.mjs" "$C/probe/"; cp -r "$H/work/node/node_modules/ws" "$C/probe/node_modules/"
  # a copy of the installed T3 Code, read only from the owner's folder
  cp -r "$HOME/.t3/runtime/versions/0.1.16/." "$C/t3/"; chmod u+rwx "$C/t3"; chmod -R go+rX "$C/t3"
  cp "$H/device/Dockerfile" "$H/device/entry.sh" "$C/"; chmod 755 "$C/entry.sh" "$C/bin/"*
  docker build -q -t zae-proto479-device "$C" ;;
start)
  docker run -d --name zae-proto479-device --hostname proto479-device --cap-drop ALL --security-opt no-new-privileges \
    --pids-limit 2000 --memory 4g --cpus 4 --init zae-proto479-device ;;
stop)
  docker rm -f zae-proto479-device >/dev/null 2>&1 || true; docker rmi zae-proto479-device >/dev/null 2>&1 || true ;;
esac
