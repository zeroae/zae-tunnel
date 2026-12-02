# THROWAWAY (ticket #24). One configuration, a plan of transfers inside the same session(s):
#   python3 rate.py --client aws|own --server own|aws --plan down:50,up:50 [--sessions K] [--runs R] [--label x] [--payload N --window B --ack-ms M]
# The server's settings (OWN_PAYLOAD ...) are those of the running agent; give them with --note so they are in the record.
import argparse, json, sys, time, threading, hashlib, subprocess, os
from rlib import *
ap = argparse.ArgumentParser()
ap.add_argument('--client', required=True); ap.add_argument('--server', required=True); ap.add_argument('--plan', required=True)
ap.add_argument('--sessions', type=int, default=1); ap.add_argument('--runs', type=int, default=1); ap.add_argument('--label', default='')
ap.add_argument('--payload', type=int, default=1024); ap.add_argument('--window', type=int, default=4 << 20); ap.add_argument('--ack-ms', type=int, default=0)
ap.add_argument('--note', default=''); ap.add_argument('--cpu', type=int, default=1)
a = ap.parse_args()
node, remote = (own_node(), OWN_PORT) if a.server == 'own' else (box_node(), BOX_PORT)
agent_pid = None
try: agent_pid = int(open(os.path.join(STATE, 'agent.pid')).read())
except Exception: pass
env = dict(ZT_PAYLOAD=str(a.payload), ZT_WINDOW_BYTES=str(a.window), ZT_ACK_MS=str(a.ack_ms))
sess = []
try:
    for i in range(a.sessions): sess.append(Session(a.client, node, remote, tag=f'{a.label} {a.client}->{a.server}', env=env))
    print('sessions open in', [round(s.t_open, 2) for s in sess], flush=True)
    for step in a.plan.split(','):
        d, mb = step.split(':'); n = int(float(mb) * 1e6) // 1024 * 1024
        for run in range(a.runs):
            res = [None] * len(sess); samples = [[] for _ in sess]; cnt = [0] * len(sess); stop = threading.Event()
            before = len(sink_log(a.server)) if d == 'up' else 0
            def sampler():
                t0 = time.time()
                while not stop.is_set():
                    for i in range(len(sess)): samples[i].append((round(time.time() - t0, 3), cnt[i]))
                    time.sleep(0.5)
            def worker(i):
                s = sess[i]; r = dict(session=i, n=n)
                try:
                    c = s.connect(); c.settimeout(60); r['t_start'] = time.time()
                    if d == 'down':
                        hdr(c, f'SRC {n}'); h = hashlib.sha256(); got = 0
                        while got < n:
                            x = c.recv(1 << 20)
                            if not x: break
                            h.update(x); got += len(x); cnt[i] = got
                        r['t_end'] = time.time(); r['ok'] = got == n and h.hexdigest() == expected_sha(n); r['got'] = got
                    else:
                        hdr(c, f'SNK {n}'); sent = 0
                        while sent < n:
                            k = min(len(BLOCK), n - sent); c.sendall(BLOCK[:k]); sent += k; cnt[i] = sent
                        r['t_sent'] = time.time(); line = read_line(c).split(); r['t_end'] = time.time()
                        r['ok'] = int(line[1]) == n and line[2].decode() == expected_sha(n); r['got'] = int(line[1])
                    c.close()
                except Exception as e: r['error'] = repr(e)
                res[i] = r
            cpu = {}
            def cpu_probe():
                time.sleep(0.3)  # first a 1 s window right at the start, so that fast runs are covered too
                p0 = sum([s.pids() for s in sess], []) + ([agent_pid] if agent_pid and a.server == 'own' else [])
                cpu['burst_pct'] = cpu_pids(p0, 1.0)
                time.sleep(4.7)
                box = []
                if a.server == 'aws':
                    t = threading.Thread(target=lambda: box.append(cpu_box(5))); t.start()
                pids = sum([s.pids() for s in sess], [])
                if agent_pid and a.server == 'own': pids.append(agent_pid)
                cpu['pct'] = cpu_pids(pids, 5)
                cpu['client_pids'] = sum([s.pids() for s in sess], []); cpu['agent_pid'] = agent_pid if a.server == 'own' else None
                if box: t.join(); cpu['box'] = box[0]
            t_run0 = time.time(); st = threading.Thread(target=sampler); st.start()
            ths = [threading.Thread(target=worker, args=(i,)) for i in range(len(sess))]
            for t in ths: t.start()
            if a.cpu: threading.Thread(target=cpu_probe, daemon=True).start()
            for t in ths: t.join()
            t_run1 = time.time(); stop.set(); st.join()
            sink = []
            if d == 'up':
                time.sleep(0.3); lines = sink_log(a.server)[before:]
                sink = [l.split() for l in lines if l[0] in 'SPE']
            stalls = []
            for sm in samples:  # longest interval without progress, per session
                m = 0; last_t, last_b = 0, 0
                for t, b in sm:
                    if b != last_b: m = max(m, t - last_t); last_t, last_b = t, b
                stalls.append(round(max(m, sm[-1][0] - last_t) if sm and sm[-1][1] < n else m, 1))
            tot = n * len(sess); secs = max(r['t_end'] - r['t_start'] for r in res if r and 't_end' in r) if all(r and 't_end' in r for r in res) else None
            ok = all(r and r.get('ok') for r in res)
            out = dict(t=now(), label=a.label, client=a.client, server=a.server, dir=d, mb=mb, run=run, sessions=len(sess), payload=a.payload if a.client == 'own' else 1024,
                window=a.window, ack_ms=a.ack_ms, note=a.note, bytes=tot, seconds=round(secs, 3) if secs else None, MBps_total=round(tot / secs / 1e6, 3) if secs else None,
                MBps_per_session=round(n / secs / 1e6, 3) if secs else None, ok=ok, longest_pause_s=stalls, cpu=cpu, per_session=res, samples=samples, sink=sink, open_s=[round(s.t_open, 2) for s in sess])
            log('runs.jsonl', out); log('bytes.jsonl', dict(t=now(), dir=d, n=tot, tag=a.label))
            print(json.dumps({k: out[k] for k in ('label', 'client', 'server', 'dir', 'mb', 'run', 'sessions', 'payload', 'seconds', 'MBps_per_session', 'MBps_total', 'ok', 'longest_pause_s', 'cpu')}), flush=True)
            if not ok: print('FAILED', [r for r in res], flush=True)
finally:
    for s in sess: s.close()
