#!/usr/bin/env python3
"""THROWAWAY driver. Runs the client binary against a running `box serve`, appends one JSON line per run to results/runs.jsonl
with the load average, the client's and the box's CPU seconds, and the bytes moved (the ledger). usage: matrix.py <stage> [port]"""
import json, os, subprocess, sys, time, resource
PORT = sys.argv[2] if len(sys.argv) > 2 else "19600"
BOXPID = int(open("state/box.pid").read())
def cpu(pid):
    f = open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()
    return (int(f[11]) + int(f[12])) / os.sysconf("SC_CLK_TCK")
def run(sc, label, **kw):
    args = ["./target/release/client", PORT, sc] + [f"{k}={v}" for k, v in kw.items()]
    env = {k: v for k, v in os.environ.items() if not k.startswith("AWS_")}
    c0, b0, r0 = cpu(BOXPID), None, resource.getrusage(resource.RUSAGE_CHILDREN)
    t = time.time()
    p = subprocess.run(args, capture_output=True, text=True, timeout=600, env=env)
    r1 = resource.getrusage(resource.RUSAGE_CHILDREN)
    try: d = json.loads(p.stdout.strip().splitlines()[-1])
    except Exception: d = {"error": "no output", "stderr": p.stderr[-300:]}
    d.update(label=label, utc=time.strftime("%H:%M:%S", time.gmtime(t)), load1=os.getloadavg()[0],
             client_cpu_s=(r1.ru_utime + r1.ru_stime) - (r0.ru_utime + r0.ru_stime), box_cpu_s=cpu(BOXPID) - c0, wall_s=time.time() - t, params=kw)
    open("results/runs.jsonl", "a").write(json.dumps(d) + "\n")
    c, b = d.get("client", {}), d.get("box", {}) or {}
    r = c if sc.endswith("down") else b
    print(label, sc, kw, "first %.0f ms total %.2f s %.1f MB/s sha_ok=%s" % (r.get("first_byte_ms", 0), r.get("total_s", 0), r.get("mbps", 0), r.get("sha_ok")), d.get("error", ""), flush=True)
    return d
S = sys.argv[1]
if S == "whole":
    for sc in ("whole_down", "whole_up"):
        run(sc, "whole-10MB", size_mb=10, par=8, part_segs=128)
        for i in range(3): run(sc, "whole-100MB", size_mb=100, par=8, part_segs=128)
        run(sc, "whole-1GB", size_mb=1000, par=8, part_segs=128)
elif S == "whole-var":
    for sc in ("whole_down", "whole_up"):
        for par in (1, 4, 16): run(sc, "whole-100MB-par", size_mb=100, par=par, part_segs=128)
        run(sc, "whole-100MB-16MiBparts", size_mb=100, par=8, part_segs=256)
elif S == "matrix":
    for sc in ("pipe_down", "pipe_up"):
        for chunk in (4, 8, 16):
            for infl in (1, 4, 8): run(sc, "pipe-192MB", size_mb=192, chunk_mb=chunk, inflight=infl)
elif S == "paced":
    for sc in ("pipe_down", "pipe_up"):
        for chunk in (4, 8, 16): run(sc, "pipe-paced-8MBps", size_mb=64, chunk_mb=chunk, inflight=4, pace_mbps=8)
elif S == "one":
    run(sys.argv[3], sys.argv[4], **dict(a.split("=") for a in sys.argv[5:]))
