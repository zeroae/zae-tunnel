# THROWAWAY (ticket #24). Round trip of a 64-byte echo that shares one session with a bulk transfer.
#   python3 lat.py --client own|aws --server own|aws [--payload N] --bulk-mb 600 [--idle 8]
# Phases in one session: idle echo; echo during a bulk download (SRC) on a second connection; echo during a bulk upload (SNK).
import argparse, socket, threading, time, json, statistics, hashlib
from rlib import *
ap = argparse.ArgumentParser()
ap.add_argument('--client', required=True); ap.add_argument('--server', required=True); ap.add_argument('--payload', type=int, default=1024)
ap.add_argument('--window', type=int, default=4 << 20); ap.add_argument('--bulk-mb', type=float, default=600); ap.add_argument('--idle', type=float, default=8)
ap.add_argument('--label', default='lat'); ap.add_argument('--note', default='')
a = ap.parse_args()
node, remote = (own_node(), OWN_PORT) if a.server == 'own' else (box_node(), BOX_PORT)
s = Session(a.client, node, remote, tag=a.label, env=dict(ZT_PAYLOAD=str(a.payload), ZT_WINDOW_BYTES=str(a.window)))
def echo(stop, out):
    c = s.connect(); c.settimeout(30); hdr(c, 'ECHO')
    while not stop.is_set():
        t = time.time(); msg = b'%063d\n' % int(t * 1e6 % 1e12)
        c.sendall(msg); got = b''
        while len(got) < 64: got += c.recv(64 - len(got))
        out.append((t, (time.time() - t) * 1000)); time.sleep(0.05)
    c.close()
def stats(v):
    v = sorted(v); n = len(v)
    return dict(n=n, median_ms=round(statistics.median(v), 1), p95_ms=round(v[int(.95 * (n - 1))], 1), p99_ms=round(v[int(.99 * (n - 1))], 1), max_ms=round(v[-1], 1)) if n else {}
def phase(name, bulk=None):
    stop = threading.Event(); out = []; th = threading.Thread(target=echo, args=(stop, out)); th.start(); res = {}
    if bulk is None: time.sleep(a.idle)
    else:
        time.sleep(1.0)  # let the echo run alone briefly, then start the bulk
        n = int(a.bulk_mb * 1e6) // 1024 * 1024; c = s.connect(); c.settimeout(60); t0 = time.time()
        if bulk == 'down':
            hdr(c, f'SRC {n}'); h = hashlib.sha256(); got = 0
            while got < n:
                d = c.recv(1 << 20)
                if not d: break
                h.update(d); got += len(d)
            ok = got == n and h.hexdigest() == expected_sha(n)
        else:
            hdr(c, f'SNK {n}'); sent = 0
            while sent < n: k = min(len(BLOCK), n - sent); c.sendall(BLOCK[:k]); sent += k
            l = read_line(c).split(); ok = int(l[1]) == n and l[2].decode() == expected_sha(n)
        dt = time.time() - t0; res = dict(bulk_ok=ok, bulk_seconds=round(dt, 2), bulk_MBps=round(n / dt / 1e6, 2), bulk_bytes=n); c.close()
        log('bytes.jsonl', dict(t=now(), dir=bulk, n=n, tag=a.label))
    time.sleep(0.5); stop.set(); th.join()
    during = [r for t, r in out if bulk is None or t >= t0 + 0.0] if bulk else [r for t, r in out]
    before = [r for t, r in out if bulk and t < t0]
    rec = dict(t=now(), label=a.label, phase=name, client=a.client, server=a.server, payload=a.payload, note=a.note, echo_alone_before_bulk=stats(before) if bulk else None, echo=stats(during), **res)
    log('lat.jsonl', rec); print(json.dumps(rec), flush=True)
try:
    phase('idle'); phase('bulk-down', 'down'); phase('bulk-up', 'up')
finally: s.close()
