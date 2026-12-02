# THROWAWAY. Pause fault: python3 fault.py --kind idle|down|up --pause SECS
# docker pause freezes the box's processes (agent included) but the box's kernel keeps ACKing TCP: it is a process freeze, NOT a packet drop.
import argparse, threading, time, json, struct, subprocess, hashlib
from lib import *
ap = argparse.ArgumentParser(); ap.add_argument('--kind', required=True); ap.add_argument('--pause', type=int, required=True); ap.add_argument('--mb', type=float, default=40)
a = ap.parse_args(); n = int(a.mb * 1e6) // 1024 * 1024
def dk(cmd): return subprocess.run(['docker', cmd, BOX], capture_output=True, text=True)
dk('unpause')
env, _ = assume(); s = Session(env, tag=f'fault {a.kind} {a.pause}')
ev = dict(); prog = dict(sent=0, got=0); echo = []; stop = threading.Event(); res = {}
def echoer():
    try:
        c = s.connect(); hdr(c, 'ECHO'); c.settimeout(300); seq = 0
        while not stop.is_set():
            t = time.time(); c.sendall(struct.pack('>Id', seq, t) + b'x' * 52); got = b''
            while len(got) < 64:
                d = c.recv(64 - len(got))
                if not d: raise EOFError('echo conn closed')
                got += d
            echo.append((t, time.time() - t)); seq += 1; time.sleep(0.15)
    except Exception as e: res['echo_error'] = repr(e); res['echo_error_t'] = time.time() - ev['t0']
def bulk():
    try:
        c = s.connect(); c.settimeout(400); res['bulk_start'] = time.time() - ev['t0']
        if a.kind == 'down':
            hdr(c, f'SRC {n}'); h = hashlib.sha256()
            while prog['got'] < n:
                d = c.recv(1 << 20)
                if not d: break
                h.update(d); prog['got'] += len(d)
            res['ok'] = prog['got'] == n and h.hexdigest() == expected_sha(n)
        else:
            hdr(c, f'SNK {n}')
            while prog['sent'] < n:
                k = min(len(BLOCK), n - prog['sent']); c.sendall(BLOCK[:k]); prog['sent'] += k
            line = read_line(c).split(); res['ok'] = int(line[1]) == n and line[2].decode() == expected_sha(n)
        res['bulk_end'] = time.time() - ev['t0']
    except Exception as e: res['bulk_error'] = repr(e); res['bulk_error_t'] = time.time() - ev['t0']
ev['t0'] = time.time(); ths = [threading.Thread(target=echoer, daemon=True)]
if a.kind != 'idle': ths.append(threading.Thread(target=bulk, daemon=True))
for t in ths: t.start()
try:
    time.sleep(10 if a.kind == 'idle' else 8)
    res['at_pause'] = dict(prog); ev['pause'] = time.time(); dk('pause')
    time.sleep(a.pause)
finally:
    dk('unpause'); ev['unpause'] = time.time()
res['at_unpause'] = dict(prog)
# wait up to 240 s for recovery (+ bulk completion)
t_limit = time.time() + int(__import__('os').environ.get('ZT_WAIT','240')); tail = None
while time.time() < t_limit:
    time.sleep(0.5)
    after = [e for e in echo if e[0] + e[1] > ev['unpause']]
    if a.kind == 'idle' and len(after) > 40: break
    if a.kind != 'idle' and ('bulk_end' in res or 'bulk_error' in res) and len(after) > 5: break
    if 'echo_error' in res and a.kind == 'idle': break
stop.set(); time.sleep(0.3)
# probe: can the same session still carry a NEW connection?
try:
    pc = s.connect(); pc.settimeout(15); hdr(pc, 'ECHO'); t = time.time(); pc.sendall(b'p'); pc.recv(1); res['new_conn_probe_s'] = round(time.time() - t, 2); pc.close()
except Exception as e: res['new_conn_probe_s'] = repr(e)
after = [e for e in echo if e[0] + e[1] > ev['unpause']]
res.update(kind=a.kind, pause_s=a.pause, n_echo=len(echo), session_alive=(s.proc.poll() is None),
    pause_at=round(ev['pause'] - ev['t0'], 1), unpause_at=round(ev['unpause'] - ev['t0'], 1),
    echo_first_reply_after_unpause_s=round(after[0][0] + after[0][1] - ev['unpause'], 2) if after else None,
    echo_worst_rtt_s=round(max(e[1] for e in echo), 2) if echo else None,
    bytes_accepted_by_client_while_paused=(res['at_unpause']['sent'] - res['at_pause']['sent']) if a.kind == 'up' else None,
    bytes_received_while_paused=(res['at_unpause']['got'] - res['at_pause']['got']) if a.kind == 'down' else None, total=dict(prog))
for t in [e for e in echo if e[1] > 1.0]: res.setdefault('echo_slow', []).append((round(t[0] - ev['t0'], 1), round(t[1], 2)))
s.close()
b = prog['got'] if a.kind == 'down' else prog['sent'] if a.kind == 'up' else 0
if b: count_bytes('box->client' if a.kind == 'down' else 'client->box', b, f'fault {a.kind} {a.pause}')
log('fault.jsonl', dict(t=now(), **res)); print(json.dumps(res))
