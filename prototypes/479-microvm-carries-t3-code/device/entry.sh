#!/bin/bash
mkdir -p ~/t3home ~/t3cwd ~/zt
export ZAE_TUNNEL_CONFIG_DIR=$HOME/zt
/opt/app/bin/zae-tunnel-test-app --http 18080 --echo 18081 --source 18082 --sink 18083 > ~/testapp.log 2>&1 &
node /opt/app/probe/probe.mjs 18096 > ~/probe.log 2>&1 &
env -i PATH=/usr/local/bin:/usr/bin:/bin HOME=$HOME T3CODE_HOME=$HOME/t3home SHELL=/bin/bash LANG=C.UTF-8 \
  /opt/app/t3/t3 serve --port 23995 --host 127.0.0.1 --base-dir $HOME/t3home --no-browser $HOME/t3cwd > ~/t3.log 2>&1 &
exec /opt/app/bin/zae-tunnel agent run
