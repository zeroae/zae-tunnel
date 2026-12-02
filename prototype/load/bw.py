# THROWAWAY. Bandwidth: python3 bw.py --dir down|up --conns N --sessions S --mb MB_PER_CONN [--label x]
import argparse, threading, time, json, socket, sys
from lib import *
ap = argparse.ArgumentParser()
ap.add_argument('--dir', required=True); ap.add_argument('--conns', type=int, default=1); ap.add_argument('--sessions', type=int, default=1)
ap.add_argument('--mb', type=float, required=True); ap.add_argument('--label', default=''); ap.add_argument('--cpu', type=int, default=1)
a = ap.parse_args()
n = int(a.mb * 1e6) // (1 << 10) * (1 << 10)
env, _ = assume()
sess = [Session(env, tag=f'bw {a.label} {a.dir}') for _ in range(a.sessions)]
total = [0]; lock = threading.Lock(); res = [None] * a.conns; samples = []; stop = threading.Event()
def sampler():
    t0 = time.time()
    while not stop.is_set():
        samples.append((time.time() - t0, total[0])); time.sleep(0.25)
def worker(i):
    s = sess[i % len(sess)]; r = dict(conn=i, session=i % len(sess), n=n)
    try:
        c = s.connect(); r['t_start'] = time.time()
        if a.dir == 'down':
            hdr(c, f'SRC {n}'); import hashlib; h = hashlib.sha256(); got = 0
            while got < n:
                d = c.recv(1 << 20)
                if not d: break
                if got == 0: r['t_first'] = time.time()
                h.update(d); got += len(d)
                with lock: total[0] += len(d)
            r['t_end'] = time.time(); r['ok'] = (got == n and h.hexdigest() == expected_sha(n)); r['got'] = got
        else:
            hdr(c, f'SNK {n}'); sent = 0; r['t_first'] = time.time()
            while sent < n:
                k = min(len(BLOCK), n - sent); c.sendall(BLOCK[:k]); sent += k
                with lock: total[0] += k
            line = read_line(c).split(); r['t_end'] = time.time()
            r['ok'] = (int(line[1]) == n and line[2].decode() == expected_sha(n)); r['got'] = int(line[1])
        c.close()
    except Exception as e: r['error'] = repr(e)
    res[i] = r
cpu = {}
def cpu_probe():
    time.sleep(10)
    pids = sum([s.plugin_pids() for s in sess], [])
    box = []
    t = threading.Thread(target=lambda: box.append(cpu_box(5))); t.start()
    cpu['client_plugin_pct'] = cpu_client(pids, 5); t.join(); cpu['box_pct'] = box[0] if box else None
try:
    t_run0 = time.time(); st = threading.Thread(target=sampler); st.start()
    ths = [threading.Thread(target=worker, args=(i,)) for i in range(a.conns)]
    for t in ths: t.start()
    if a.cpu: threading.Thread(target=cpu_probe, daemon=True).start()
    for t in ths: t.join()
    t_run1 = time.time(); stop.set(); st.join()
    if a.cpu: time.sleep(0.1)
finally:
    for s in sess: s.close()
tot = a.conns * n
count_bytes('box->client' if a.dir == 'down' else 'client->box', tot, f'bw {a.label}')
# steady state: aggregate rate between the time 20% and 90% of bytes had passed
def tat(frac):
    for t, b in samples:
        if b >= frac * tot: return t, b
t20, t90 = tat(0.2), tat(0.9)
steady = (t90[1] - t20[1]) / (t90[0] - t20[0]) if t20 and t90 and t90[0] > t20[0] else None
overall = tot / (t_run1 - t_run0)
out = dict(t=now(), label=a.label, dir=a.dir, conns=a.conns, sessions=a.sessions, bytes_per_conn=n, total=tot,
    seconds=round(t_run1 - t_run0, 2), overall_MBps=round(overall / 1e6, 3), steady_MBps=round(steady / 1e6, 3) if steady else None,
    all_ok=all(r and r.get('ok') for r in res), cpu=cpu, per_conn=res,
    per_conn_MBps=[round(r['n'] / (r['t_end'] - r['t_start']) / 1e6, 3) for r in res if r and 't_end' in r])
log('bw.jsonl', out)
print(json.dumps({k: v for k, v in out.items() if k != 'per_conn'}))
