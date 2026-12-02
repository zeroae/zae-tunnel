# THROWAWAY: stall hunt. Opens N sessions with the AWS client to our agent and downloads with nc|sha256sum (no Python in the receive path).
import sys, time, subprocess, json
from rlib import *
n = int(float(sys.argv[2]) * 1e6) // 1024 * 1024; trials = int(sys.argv[1]); exp = expected_sha(n)
for i in range(trials):
    s = Session('aws', own_node(), OWN_PORT, tag='trial-nc')
    t = time.time()
    try:
        out = subprocess.run(["bash", "-c", f"exec 2>/dev/null; head -c {n} < <( ( (printf 'SRC {n}\n'; sleep 28) | timeout 28 nc 127.0.0.1 {s.local} ) 2>/dev/null ) | sha256sum"], capture_output=True, text=True, timeout=40); print(out.stderr[:200]); out = out.stdout.split()[0]
        dt = time.time() - t; r = dict(ok=out == exp, seconds=round(dt, 2), MBps=round(n / dt / 1e6, 2) if out == exp else None)
    except Exception as e: r = dict(error=repr(e))
    log('trial.jsonl', dict(t=now(), n=n, **r)); log('bytes.jsonl', dict(t=now(), dir='down', n=n, tag='trial-nc')); print(r, flush=True)
    s.close()
