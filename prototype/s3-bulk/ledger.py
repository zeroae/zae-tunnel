#!/usr/bin/env python3
"""Bytes moved to/from S3: client counters + the box's cumulative counters (last line of each box process is the box total).
Everything else (baseline runs, probes) is added from results/other_bytes.txt (one number of bytes per line)."""
import json
up = down = 0; last = {"up": 0, "down": 0}
for l in open("results/runs.jsonl"):
    d = json.loads(l); up += d.get("client_up_bytes", 0); down += d.get("client_down_bytes", 0)
    if d.get("box_cum_up") is not None: last = {"up": d["box_cum_up"], "down": d["box_cum_down"]}
other = sum(int(x) for x in open("results/other_bytes.txt").read().split()) if __import__("os").path.exists("results/other_bytes.txt") else 0
print(json.dumps({"client_up": up, "client_down": down, "box_up_in_serve_process": last["up"], "box_down_in_serve_process": last["down"], "other": other,
 "total_GB": (up + down + last["up"] + last["down"] + other) / 1e9}))
