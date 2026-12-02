# THROWAWAY. Echo latency: python3 lat.py --mode idle|same-down|same-up|other-down|other-up [--secs 60]
import argparse, threading, time, json, struct, statistics
from lib import *
ap = argparse.ArgumentParser(); ap.add_argument('--mode', required=True); ap.add_argument('--secs', type=int, default=60); ap.add_argument('--label', default='')
a = ap.parse_args()
env, _ = assume()
s1 = Session(env, tag=f'lat {a.mode}'); s2 = s1
if a.mode.startswith('other'): s2 = Session(env, tag=f'lat {a.mode} bulk')
stop = threading.Event(); moved = [0]
def bulk(direction):
    try:
        c = s2.connect(); n = 10**9
        if direction == 'down':
            hdr(c, f'SRC {n}')
            while not stop.is_set():
                d = c.recv(1 << 20)
                if not d: break
                moved[0] += len(d)
        else:
            hdr(c, f'SNK {n}')
            while not stop.is_set():
                c.sendall(BLOCK); moved[0] += len(BLOCK)
        c.close()
    except Exception as e: print('bulk', e)
c = s1.connect(); hdr(c, 'ECHO'); rtts = []; times = []
bt = None
if a.mode != 'idle':
    bt = threading.Thread(target=bulk, args=(a.mode.split('-')[1],), daemon=True); bt.start(); time.sleep(8)  # let the bulk reach steady state
t_end = time.time() + a.secs; seq = 0
try:
    while time.time() < t_end:
        t = time.time(); c.sendall(struct.pack('>Id', seq, t) + b'x' * 52); got = b''
        while len(got) < 64: got += c.recv(64 - len(got))
        r = time.time() - t; rtts.append(r * 1000); times.append(t); seq += 1
        time.sleep(max(0, 0.15 - r))
finally:
    stop.set(); c.close()
    for s in {id(s1): s1, id(s2): s2}.values(): s.close()
    d = 'box->client' if a.mode.endswith('down') else 'client->box'
    if moved[0]: count_bytes(d, moved[0], f'lat {a.mode}')
q = statistics.quantiles(rtts, n=100)
out = dict(t=now(), mode=a.mode, n=len(rtts), median_ms=round(statistics.median(rtts), 1), p95_ms=round(q[94], 1), p99_ms=round(q[98], 1),
    max_ms=round(max(rtts), 1), min_ms=round(min(rtts), 1), bulk_MBps=round(moved[0] / (a.secs + 8) / 1e6, 3), rtts_ms=[round(x, 1) for x in rtts])
log('lat.jsonl', out); print(json.dumps({k: v for k, v in out.items() if k != 'rtts_ms'}))
