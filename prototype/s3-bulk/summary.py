#!/usr/bin/env python3
"""THROWAWAY. Prints the markdown tables of RESULTS.md from results/runs.jsonl."""
import json, statistics as st
R = [json.loads(l) for l in open("results/runs.jsonl")]
def rx(d): return d["client"] if d["scenario"].endswith("down") else d["box"]   # the receiver's half
def f(x, n=0): return f"{x:.{n}f}"
print("## whole object (receiver's numbers; times from the sender's start, encryption included)")
print("| direction | size | runs | par x part | first plaintext byte (ms) | total (s) | MB/s | sha ok | client CPU s | box CPU s |"); print("|---|---|---|---|---|---|---|---|---|---|")
groups = {}
for d in R:
    if d["label"].startswith("whole"): groups.setdefault((d["scenario"], d["label"], d["par"], d["part_segs"]), []).append(d)
for (sc, lab, par, ps), ds in groups.items():
    r = [rx(d) for d in ds]
    print(f"| {'box -> client' if sc=='whole_down' else 'client -> box'} | {lab.replace('whole-','')} | {len(ds)} | {par} x {ps*64//1024} MiB | " + " / ".join(f(x['first_byte_ms']) for x in r) + " | " + " / ".join(f(x['total_s'],2) for x in r) + " | " + " / ".join(f(x['mbps'],1) for x in r) + f" | {all(x['sha_ok'] for x in r)} | {f(st.mean(d['client_cpu_s'] for d in ds),1)} | {f(st.mean(d['box_cpu_s'] for d in ds),1)} |")
for title, lab in (("pipeline, unpaced (a source faster than S3)", "pipe-192MB"), ("pipeline 1 GB", "pipe-1GB"), ("pipeline paced at 8 MB/s (what a byte sees when S3 is not the limit)", "pipe-paced-8MBps")):
    print(f"\n## {title}")
    print("| direction | chunk MiB | in flight | size MB | first byte ms | total s | MB/s overall | MB/s steady (middle half) | delay p50 / p95 / max ms (chunk ready -> delivered) | sha ok | client CPU s | box CPU s |"); print("|---|---|---|---|---|---|---|---|---|---|---|---|")
    for d in R:
        if d["label"] == lab:
            x = rx(d)
            print(f"| {'box -> client' if d['scenario']=='pipe_down' else 'client -> box'} | {d['chunk']>>20} | {d['inflight']} | {d['size']//1000000} | {f(x['first_byte_ms'])} | {f(x['total_s'],2)} | {f(x['mbps'],1)} | {f(x['steady_mbps'],1)} | {f(x['delay_ms_p50'])} / {f(x['delay_ms_p95'])} / {f(x['delay_ms_max'])} | {x['sha_ok']} | {f(d['client_cpu_s'],1)} | {f(d['box_cpu_s'],1)} |")
print("\nretries:", sum(d["retries"] for d in R), " control-socket bytes per chunk (pipe_down 1 GB, 4 MiB):", [round(d["ctl_bytes"] / (d["size"] / d["chunk"])) for d in R if d["label"] == "pipe-1GB"])
