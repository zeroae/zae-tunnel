#!/bin/sh
# THROWAWAY. Uses the 7-day presigned URL minted by `box probe` once before and once after the node credentials that signed it expired.
cd "$(dirname "$0")"
T=$(head -1 state/long_url.txt)
sleep $(( T + 3300 - $(date +%s) ))   # 55 minutes after minting: credentials still valid
./target/release/box probe-old >> results/probe_old.jsonl
sleep $(( T + 3720 - $(date +%s) ))   # 62 minutes after minting: expired
./target/release/box probe-old >> results/probe_old.jsonl
