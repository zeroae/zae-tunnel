#!/usr/bin/env bash
# rec.sh NAME cmd...   run a command, print and append "$ cmd" plus its output, account id redacted, to out/NAME.txt
cd "$(dirname "$0")"; . ./env.sh
n=$1; shift
{ echo "\$ $*"; echo "# $(date -u +%FT%TZ)"; "$@" 2>&1; echo "# exit=$?"; echo; } | redact | tee -a "out/$n.txt"
