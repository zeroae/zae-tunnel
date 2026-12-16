#!/usr/bin/env bash
# PROTOTYPE #480 (479's): builds and runs the device containers. usage: device.sh build|start [n]|stop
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
  docker build -q -t zae-proto480-device "$C" ;;
start)
  n=${2:-1}; s=$([ "$n" = 1 ] || echo "-$n")
  docker run -d --name "zae-proto480-device$s" --hostname "proto480-device$s" --cap-drop ALL --security-opt no-new-privileges \
    --pids-limit 2000 --memory 4g --cpus 4 --init zae-proto480-device ;;
stop)
  for c in $(docker ps -a --format '{{.Names}}' | grep '^zae-proto480-device' || true); do docker rm -f "$c" >/dev/null; done
  docker rmi zae-proto480-device >/dev/null 2>&1 || true ;;
esac
