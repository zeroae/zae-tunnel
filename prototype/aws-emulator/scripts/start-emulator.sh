#!/usr/bin/env bash
# Starts the emulator in server mode: free port, telemetry off, auth off, private HOME (run/home). PID in run/emu.pid.
# Stop it with: kill "$(cat run/emu.pid)"
cd "$(dirname "$0")/.."
mkdir -p run/home
HOME="$PWD/run/home" EMULATOR_TELEMETRY=off nohup tools/emu/opt/aws-emulator/bin/aws-emulator \
  --port 0 --telemetry off --auth off --idle-timeout 7200 > run/emu.log 2>&1 &
echo $! > run/emu.pid
sleep 3   # it logs its endpoint within about a second
grep -o '"endpoint_url":"[^"]*' run/emu.log | head -1 | cut -d'"' -f4
