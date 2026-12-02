# THROWAWAY. Runs INSIDE the client container (zae-tunnel-drop-client). AWS's own client
# (aws ssm start-session + session-manager-plugin) plus the app side of the tunnel, so that
# cutting the container's network never touches the app's socket.
#
# Control: JSON-less text commands on stdin, one per line; events (JSON) on stdout.
#   echo NAME steady|idle [interval_s]   open a connection, ECHO mode. steady: write 64 B every interval
#                                          (default 0.1 s) and read the echo. idle: one exchange, then silent.
#   probe NAME                           send 64 B on an idle echo connection, record the round trip
#   down BYTES | up BYTES                bulk transfer from / to the box app, SHA-256 checked
#   status                               one JSON line: state of everything
#   killclient                           SIGKILL the plugin and the aws process (pids recorded)
#   finish                               stop, write the raw record, end the session, exit
# Usage: clientside.py NAME PLUGIN_VERSION [remote_port]   (credentials come in as AWS_* env vars)
import os, sys, time, json, socket, subprocess, threading, hashlib, random, signal, struct, re

NAME, PV = sys.argv[1], sys.argv[2]
REMOTE = int(sys.argv[3]) if len(sys.argv) > 3 else 9000
NODE = os.environ['ZT_NODE']
OUT = '/w/out'; os.makedirs(OUT, exist_ok=True)
BLOCK = random.Random(42).randbytes(1 << 20)
lock = threading.Lock()
def ev(**k):
    k.setdefault('t', time.time())
    with lock: print(json.dumps(k), flush=True)
def expected_sha(n):
    h = hashlib.sha256(); left = n
    while left: k = min(left, len(BLOCK)); h.update(BLOCK[:k]); left -= k
    return h.hexdigest()
def free_port():
    s = socket.socket(); s.bind(('127.0.0.1', 0)); p = s.getsockname()[1]; s.close(); return p

LOCAL = free_port()
env = dict(os.environ); env['PATH'] = f'/opt/plugin/{PV}:' + env['PATH']
open('/var/log/plugin/plugin.log', 'w').close()
awslog = open(f'{OUT}/{NAME}.aws.log', 'w')
t0 = time.time()
proc = subprocess.Popen(['aws', 'ssm', 'start-session', '--target', NODE, '--document-name', 'AWS-StartPortForwardingSession',
    '--parameters', f'portNumber={REMOTE},localPortNumber={LOCAL}'], env=env, stdout=awslog, stderr=subprocess.STDOUT, text=True)
ev(ev='session_start', aws_pid=proc.pid, local=LOCAL, plugin=PV)
t_accept = None; open_err = None
OPEN_TO = float(os.environ.get('ZT_OPEN_TIMEOUT', '30'))
while time.time() < t0 + OPEN_TO:
    if proc.poll() is not None: open_err = f'aws exited {proc.returncode} before the port accepted'; break
    try: socket.create_connection(('127.0.0.1', LOCAL), timeout=0.2).close(); t_accept = time.time(); break
    except OSError: time.sleep(0.02)
def sid():
    try: m = re.search(r'SessionId: (\S+)', open(f'{OUT}/{NAME}.aws.log').read()); return m.group(1) if m else None
    except OSError: return None
def plugin_pids():
    try: return [int(x) for x in subprocess.check_output(['pgrep', '-P', str(proc.pid)], text=True).split()]
    except subprocess.CalledProcessError: return []
ev(ev='ready', open_s=(t_accept - t0) if t_accept else None, error=open_err, session_id=sid(), plugin_pids=plugin_pids())
if not t_accept:
    ev(ev='open_failed', aws_rc=proc.poll());
    time.sleep(0.5)

conns = {}      # name -> dict(sock, thread, samples, errors)
bulks = []
ECHO_REC = {}   # name -> list of [seq, send_t, recv_t|None]
def connect():
    c = socket.create_connection(('127.0.0.1', LOCAL), timeout=10); c.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1); c.settimeout(None); return c
def exchange(c, rec, seq):
    t = time.time(); c.sendall(struct.pack('>Id', seq, t) + b'x' * 52); r = [seq, t, None]; rec.append(r)
    got = b''
    while len(got) < 64:
        d = c.recv(64 - len(got))
        if not d: raise EOFError('echo connection closed by peer')
        got += d
    r[2] = time.time()
def echo_thread(name, mode, interval):
    st = conns[name]; rec = ECHO_REC[name]
    try:
        c = connect(); st['sock'] = c; c.sendall(b'ECHO\n'); seq = 0
        exchange(c, rec, seq); seq += 1; st['ready'] = True
        while not st['stop']:
            if mode == 'steady':
                exchange(c, rec, seq); seq += 1; time.sleep(interval)
            else:
                if st['probe']:
                    st['probe'] = False; exchange(c, rec, seq); seq += 1; ev(ev='probe_done', name=name, rtt=rec[-1][2] - rec[-1][1])
                time.sleep(0.02)
    except Exception as e:
        st['error'] = repr(e); st['error_t'] = time.time(); ev(ev='echo_error', name=name, error=repr(e))
def bulk_thread(kind, n, b):
    try:
        c = connect(); c.settimeout(900); b['start'] = time.time()
        if kind == 'down':
            c.sendall(f'SRC {n}\n'.encode()); h = hashlib.sha256()
            while b['bytes'] < n:
                d = c.recv(1 << 20)
                if not d: break
                h.update(d); b['bytes'] += len(d)
            b['ok'] = b['bytes'] == n and h.hexdigest() == expected_sha(n)
        else:
            c.sendall(f'SNK {n}\n'.encode())
            while b['bytes'] < n:
                k = min(len(BLOCK), n - b['bytes']); c.sendall(BLOCK[:k]); b['bytes'] += k
            line = b''
            while not line.endswith(b'\n'):
                d = c.recv(1)
                if not d: raise EOFError('closed before checksum line')
                line += d
            p = line.split(); b['box_got'] = int(p[1]); b['ok'] = int(p[1]) == n and p[2].decode() == expected_sha(n)
        b['end'] = time.time(); ev(ev='bulk_done', kind=kind, ok=b['ok'], secs=b['end'] - b['start'])
    except Exception as e:
        b['error'] = repr(e); b['error_t'] = time.time(); ev(ev='bulk_error', kind=kind, error=repr(e), bytes=b['bytes'])
def sampler():
    while not sampler_stop.is_set():
        for b in bulks:
            if 'end' not in b and 'error_t' not in b: b['samples'].append((time.time(), b['bytes']))
        time.sleep(0.25)
sampler_stop = threading.Event(); threading.Thread(target=sampler, daemon=True).start()

def stalls(samples, thresh):
    out = []; last_t, last_b = (samples[0] if samples else (None, None))
    for t, b in samples[1:]:
        if b != last_b:
            if t - last_t > thresh: out.append((round(last_t, 2), round(t - last_t, 2)))
            last_t, last_b = t, b
    return out
def echo_summary(name):
    rec = ECHO_REC[name]; st = conns[name]
    done = [r for r in rec if r[2]]; slow = [(round(r[1], 2), round(r[2] - r[1], 2)) for r in done if r[2] - r[1] > 1.0]
    pend = [round(r[1], 2) for r in rec if not r[2]]
    return dict(sent=len(rec), received=len(done), max_rtt=round(max([r[2] - r[1] for r in done], default=0), 3), slow=slow[:20], unanswered_sent_at=pend[:5],
        error=st.get('error'), error_t=st.get('error_t'))
def bulk_summary(b):
    return dict(kind=b['kind'], want=b['want'], bytes=b['bytes'], ok=b.get('ok'), start=b.get('start'), end=b.get('end'), error=b.get('error'), error_t=b.get('error_t'),
        stalls_gt1s=stalls(b['samples'], 1.0)[:20], box_got=b.get('box_got'))
def status():
    return dict(ev='status', aws_rc=proc.poll(), plugin_pids=plugin_pids(), echo={n: echo_summary(n) for n in conns}, bulk=[bulk_summary(b) for b in bulks], session_id=sid())

for line in sys.stdin:
    p = line.split()
    if not p: continue
    cmd = p[0]
    try:
        if cmd == 'echo':
            n, mode = p[1], p[2]; conns[n] = dict(stop=False, probe=False); ECHO_REC[n] = []
            th = threading.Thread(target=echo_thread, args=(n, mode, float(p[3]) if len(p) > 3 else 0.1), daemon=True); th.start(); conns[n]['thread'] = th
            for _ in range(300):
                if conns[n].get('ready') or conns[n].get('error'): break
                time.sleep(0.05)
            ev(ev='echo_started', name=n, ready=bool(conns[n].get('ready')), error=conns[n].get('error'))
        elif cmd == 'probe':
            conns[p[1]]['probe'] = True
        elif cmd in ('down', 'up'):
            b = dict(kind=cmd, want=int(p[1]), bytes=0, samples=[]); bulks.append(b)
            threading.Thread(target=bulk_thread, args=(cmd, int(p[1]), b), daemon=True).start(); ev(ev='bulk_started', kind=cmd)
        elif cmd == 'touch':
            c_ = connect(); c_.sendall(b'ECHO\n'); c_.sendall(b'x'); c_.recv(1); c_.close(); ev(ev='touched')
        elif cmd == 'status':
            ev(**status())
        elif cmd == 'killclient':
            pids = plugin_pids() + [proc.pid]
            for q in pids:
                try: os.kill(q, signal.SIGKILL)
                except OSError: pass
            ev(ev='killed', pids=pids)
        elif cmd == 'finish':
            break
    except Exception as e:
        ev(ev='cmd_error', cmd=cmd, error=repr(e))
for c in conns.values(): c['stop'] = True
time.sleep(0.3)
final = status(); final['ev'] = 'final'
alive = proc.poll() is None
plugin_pids_seen = plugin_pids()
for q in plugin_pids():
    try: os.kill(q, signal.SIGINT)
    except OSError: pass
try: proc.wait(timeout=8)
except subprocess.TimeoutExpired: proc.kill(); proc.wait()
final['aws_alive_at_finish'] = alive
for q in plugin_pids_seen:
    try: os.kill(q, signal.SIGKILL)
    except OSError: pass
json.dump(dict(final=final, raw=dict(echo=ECHO_REC, bulk=[dict(b, samples=b['samples'][::4]) for b in bulks])), open(f'{OUT}/{NAME}.json', 'w'))
os.system(f'cp /var/log/plugin/plugin.log {OUT}/{NAME}.plugin.log')
ev(**final)
