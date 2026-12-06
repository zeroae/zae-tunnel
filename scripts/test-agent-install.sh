#!/usr/bin/env bash
# Runs the agent's install test (crates/zae-tunnel/tests/installed.rs) against a real
# systemd user manager, in a container whose first process is systemd, on this machine's
# Docker:
#
#   scripts/test-agent-install.sh
#
# The test installs the agent as a unit of the person's own systemd, and needs lingering
# turned off and on. A zeroae/ci-runner job runs in a container that has no systemd and
# drives its host's Docker, so the test is built here and run there. The container sees
# only this checkout and its build folder, read-only, each at the path it has here, and
# runs the test as a user of its own, so nothing is installed for whoever runs this. It
# needs Docker and `jq`.
set -euo pipefail

cd "$(dirname "$0")/.."
root=$PWD
target=$(cargo metadata --format-version 1 --no-deps | jq -r .target_directory)
test=$(
  cargo test -p zae-tunnel --test installed --locked --no-run --message-format=json-render-diagnostics |
    jq -r 'select(.reason == "compiler-artifact" and .target.name == "installed" and .executable != null) | .executable'
)
if [[ ! -x "$test" ]]; then
  echo "cargo named no test program for tests/installed.rs: '$test'" >&2
  exit 1
fi

image=zae-tunnel-agent-install
docker build --quiet --tag "$image" - >/dev/null <<'EOF'
FROM ubuntu:24.04
# The user's own systemd, logind for lingering, a bus for logind, and the certificates
# the agent reaches AWS with: without them it stops as it starts.
RUN apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      systemd systemd-sysv dbus libpam-systemd ca-certificates \
 && rm -rf /var/lib/apt/lists/* \
 && userdel --remove ubuntu
STOPSIGNAL SIGRTMIN+3
CMD ["/sbin/init"]
EOF

name=$(
  docker run --detach --privileged --cgroupns=private \
    --tmpfs /run --tmpfs /run/lock \
    --volume "$root:$root:ro" --volume "$target:$target:ro" \
    "$image"
)
# On a failure, what systemd said of the agent's unit goes to the log before the container.
trap 'status=$?
if ((status != 0)); then
  docker exec "$name" journalctl --no-pager --lines 200 || true
fi
docker rm --force "$name" >/dev/null' EXIT

# systemd takes a moment to come up; `degraded` is up with a unit that failed, which a
# container has (no consoles, no kernel modules).
for _ in $(seq 60); do
  state=$(docker exec "$name" systemctl is-system-running 2>/dev/null || true)
  [[ "$state" == running || "$state" == degraded ]] && break
  sleep 1
done
if [[ "$state" != running && "$state" != degraded ]]; then
  echo "systemd did not come up in the container: ${state:-no answer}" >&2
  exit 1
fi

user=zae-tunnel-test
docker exec "$name" useradd --create-home "$user"
uid=$(docker exec "$name" id -u "$user")
for verb in disable-linger enable-linger; do
  docker exec "$name" loginctl "$verb" "$user"
  docker exec "$name" systemctl start "user@$uid.service"
  docker exec --user "$user" --workdir "$root" \
    --env HOME="/home/$user" --env XDG_RUNTIME_DIR="/run/user/$uid" \
    --env ZAE_TUNNEL_TEST_INSTALL=1 \
    "$name" "$test" --ignored --nocapture
done
