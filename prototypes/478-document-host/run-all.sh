#!/usr/bin/env bash
# Runs every script in order and writes results.txt. About 30 minutes. Needs the playwright-core symlink (see README).
cd "$(dirname "$0")" || exit 1
VER=$(node -e 'import("./lab.mjs").then(async (m) => { const b = await m.launch(); console.log(b.version()); await b.close(); })')
{
  echo "# Chromium $VER (Playwright build 1255), headless, $(uname -sm), $(date -u +%Y-%m-%d). Loopback, *.localhost names, no tunnel, no AWS."
  echo "# Each section: the command, then what it printed. 'x' / 'y' is the way of the paths (point 3), 'site' / 'sub' the kind of document host."
  run() { echo; echo "################ node $*"; timeout 1500 node "$@" 2>&1; }
  run p1.mjs 10 site y
  run p1.mjs 10 sub y
  run p1.mjs 10 site x
  run p2.mjs 10
  run p3.mjs
  run p4.mjs site y
  run p4.mjs sub y
  run p4.mjs site x
  run p5.mjs site y
  run p5.mjs sub y
  run p5.mjs site x
  run p6.mjs 10
  run p6x.mjs
  run p7.mjs
  run p8.mjs 10
  run p9.mjs 10
  run p9.mjs 10 sub
} > results.txt
echo "wrote results.txt"
