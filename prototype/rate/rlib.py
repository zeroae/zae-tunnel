# THROWAWAY (ticket #24). Measurement helpers. Every session and every transferred byte is logged under results/.
import os, sys, time, json, socket, subprocess, hashlib, random, threading, signal, datetime, re, itertools
HERE = os.path.dirname(os.path.abspath(__file__)); RES = os.path.join(HERE, 'results'); STATE = os.path.join(HERE, 'agent', 'state')
os.makedirs(RES, exist_ok=True)
os.environ.setdefault('AWS_PROFILE', 'zeroae-code/ZAEPowerUserAccess'); os.environ['AWS_REGION'] = os.environ['AWS_DEFAULT_REGION'] = 'us-east-1'
BOX = 'zae-tunnel-rate-box'
OWN_PORT, BOX_PORT = 19400, 9000
BLOCK = random.Random(42).randbytes(1 << 20)
def now(): return datetime.datetime.now(datetime.timezone.utc).strftime('%Y-%m-%dT%H:%M:%S.%fZ')
def log(fn, rec):
    with open(os.path.join(RES, fn), 'a') as f: f.write(json.dumps(rec) + '\n')
def own_node(): return json.load(open(os.path.join(STATE, 'registration.json')))['instance_id']
def box_node():
    out = subprocess.check_output(['aws', 'ssm', 'describe-instance-information', '--filters', 'Key=tag:zae-tunnel,Values=rate',
        '--query', "InstanceInformationList[?ComputerName=='%s'].InstanceId" % BOX, '--output', 'text'], text=True).strip()
    return out
_exp = {}
def expected_sha(n):
    if n not in _exp:
        h = hashlib.sha256(); left = n
        while left: k = min(len(BLOCK), left); h.update(BLOCK[:k]); left -= k
        _exp[n] = h.hexdigest()
    return _exp[n]
_ports = itertools.count(19410)
def next_port():
    while True:
        p = next(_ports)
        assert p < 19500, 'out of ports'
        s = socket.socket()
        try: s.bind(('127.0.0.1', p)); s.close(); return p
        except OSError: s.close()
def children(pid):
    try: return [int(x) for x in subprocess.check_output(['pgrep', '-P', str(pid)], text=True).split()]
    except subprocess.CalledProcessError: return []
def aws_json(args):
    return subprocess.check_output(['aws'] + args, text=True)
class Session:
    """kind 'aws': AWS CLI + session-manager-plugin is the client. kind 'own': StartSession through the CLI with a stand-in plugin, our client binary carries the data."""
    def __init__(self, kind, node, remote, tag='', env=None):
        self.kind, self.tag, self.node = kind, tag, node; self.local = next_port(); self.t0 = time.time(); self.sid = None
        base = os.path.join(STATE, f'sess_{int(time.time())}_{self.local}')
        args = ['aws', 'ssm', 'start-session', '--target', node, '--document-name', 'AWS-StartPortForwardingSession', '--parameters', f'portNumber={remote},localPortNumber={self.local}']
        if kind == 'aws':
            self.logf = open(base + '.log', 'w'); self.proc = subprocess.Popen(args, stdout=self.logf, stderr=subprocess.STDOUT, text=True)
            self.client_pid = self.proc.pid
            log('sessions.jsonl', dict(t=now(), kind=kind, tag=tag, node=node, local=self.local))
            self._wait(base + '.log', 'Waiting for connections')
            m = re.search(r'SessionId: (\S+)', open(base + '.log').read()); self.sid = m and m.group(1)
        else:
            e = dict(os.environ); e['PATH'] = os.path.join(HERE, 'bin', 'fake') + ':' + e['PATH']; e['ZT_OUT'] = base + '.json'
            log('sessions.jsonl', dict(t=now(), kind=kind, tag=tag, node=node, local=self.local))
            subprocess.run(args, env=e, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=60)
            self.sid = json.load(open(base + '.json'))['SessionId']
            ce = dict(os.environ); ce.update(env or {})
            self.logf = open(base + '.log', 'w')
            self.proc = subprocess.Popen([os.path.join(HERE, 'client/target/release/zt-rate-client'), base + '.json', str(self.local)], env=ce, stdout=self.logf, stderr=subprocess.STDOUT, text=True)
            self.client_pid = self.proc.pid
            self._wait(base + '.log', 'listening')
        self.t_open = time.time() - self.t0
    def _wait(self, fn, needle, timeout=60):
        end = time.time() + timeout
        while time.time() < end:
            if self.proc.poll() is not None:
                if self.sid: subprocess.run(['aws', 'ssm', 'terminate-session', '--session-id', self.sid], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=30)
                raise RuntimeError(f'client died: {open(fn).read()[-500:]}')
            if needle in open(fn).read(): return
            time.sleep(0.05)
        self.close(); raise RuntimeError('session never became ready: ' + open(fn).read()[-500:])
    def pids(self):  # processes whose CPU is reported
        return children(self.proc.pid) if self.kind == 'aws' else [self.proc.pid]
    def connect(self):
        c = socket.create_connection(('127.0.0.1', self.local)); c.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1); return c
    def close(self):
        if self.kind == 'aws':
            for p in self.pids():
                try: os.kill(p, signal.SIGINT)
                except OSError: pass
        else: self.proc.terminate()
        try: self.proc.wait(timeout=8)
        except subprocess.TimeoutExpired:
            for p in self.pids():
                try: os.kill(p, signal.SIGKILL)
                except OSError: pass
            self.proc.kill(); self.proc.wait()
        if self.sid: subprocess.run(['aws', 'ssm', 'terminate-session', '--session-id', self.sid], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=30)
def cpu_pids(pids, secs):
    tck = os.sysconf('SC_CLK_TCK')
    def rd(p):
        try: f = open(f'/proc/{p}/stat').read().rsplit(')', 1)[1].split(); return int(f[11]) + int(f[12])
        except Exception: return None
    a = {p: rd(p) for p in pids}; t = time.time(); time.sleep(secs); dt = time.time() - t
    return {p: round(100.0 * (rd(p) - a[p]) / tck / dt, 1) for p in pids if a[p] is not None and rd(p) is not None}
def cpu_box(secs):
    return subprocess.check_output(['docker', 'exec', BOX, 'python3', '/opt/box_cpu.py', str(secs)], text=True, timeout=secs + 30).strip()
def read_line(c):
    b = b''
    while not b.endswith(b'\n'):
        d = c.recv(1)
        if not d: raise EOFError
        b += d
    return b
def hdr(c, s): c.sendall(s.encode() + b'\n')
def sink_log(server):
    """lines of the app's log at the receiving end (progress of uploads)"""
    if server == 'own':
        try: return open(os.path.join(STATE, 'app.log')).read().splitlines()
        except FileNotFoundError: return []
    return subprocess.check_output(['docker', 'exec', BOX, 'cat', '/var/log/rate_app.log'], text=True).splitlines()
