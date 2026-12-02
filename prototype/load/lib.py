# THROWAWAY measurement helpers. Client side. Every session and every byte is logged.
import os, sys, time, json, socket, subprocess, hashlib, random, threading, signal, datetime
HERE = os.path.dirname(os.path.abspath(__file__)); RES = os.path.join(HERE, 'results')
NODE = os.environ.get('ZT_NODE', 'mi-09cd32c5aaffc9cdb')
ROLE = 'PowerUserPB-zae-tunnel-sandbox-client'
BOX = 'zae-tunnel-sandbox-box'
BOX_PORT = 9000
BLOCK = random.Random(42).randbytes(1 << 20)
os.environ.setdefault('AWS_PROFILE', 'zeroae-code/ZAEPowerUserAccess')
os.environ['AWS_REGION'] = os.environ['AWS_DEFAULT_REGION'] = 'us-east-1'
def now(): return datetime.datetime.now(datetime.timezone.utc).strftime('%Y-%m-%dT%H:%M:%S.%fZ')
def log(fn, rec):
    with open(os.path.join(RES, fn), 'a') as f: f.write(json.dumps(rec) + '\n')
def count_bytes(direction, n, tag=''): log('bytes.jsonl', dict(t=now(), dir=direction, n=n, tag=tag))
_exp = {}
def expected_sha(n):
    if n not in _exp:
        h = hashlib.sha256(); left = n
        while left: k = min(left, len(BLOCK)); h.update(BLOCK[:k]); left -= k
        _exp[n] = h.hexdigest()
    return _exp[n]
def assume():
    """returns (env, seconds) for the client role; the secrets stay in memory"""
    t = time.time()
    acct = subprocess.check_output(['aws', 'sts', 'get-caller-identity', '--query', 'Account', '--output', 'text'], text=True).strip()
    t1 = time.time()
    out = subprocess.check_output(['aws', 'sts', 'assume-role', '--role-arn', f'arn:aws:iam::{acct}:role/{ROLE}', '--role-session-name', 'zt-load',
        '--query', 'Credentials.[AccessKeyId,SecretAccessKey,SessionToken]', '--output', 'text'], text=True).split()
    t2 = time.time()
    env = dict(os.environ); env.pop('AWS_PROFILE', None)
    env.update(AWS_ACCESS_KEY_ID=out[0], AWS_SECRET_ACCESS_KEY=out[1], AWS_SESSION_TOKEN=out[2])
    return env, dict(get_caller_identity=t1 - t, assume_role=t2 - t1)
def free_port():
    s = socket.socket(); s.bind(('127.0.0.1', 0)); p = s.getsockname()[1]; s.close(); return p
def children(pid):
    try: return [int(x) for x in subprocess.check_output(['pgrep', '-P', str(pid)], text=True).split()]
    except subprocess.CalledProcessError: return []
class Session:
    def __init__(self, env, remote=BOX_PORT, tag=''):
        self.local = free_port(); self.tag = tag
        self.t0 = time.time()
        self.proc = subprocess.Popen(['aws', 'ssm', 'start-session', '--target', NODE, '--document-name', 'AWS-StartPortForwardingSession',
            '--parameters', f'portNumber={remote},localPortNumber={self.local}'], env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        log('sessions.jsonl', dict(t=now(), tag=tag, aws_pid=self.proc.pid, local=self.local))
        self.t_accept = None
        deadline = time.time() + 60
        while time.time() < deadline:
            if self.proc.poll() is not None: raise RuntimeError('session died: ' + self.proc.stdout.read())
            try:
                socket.create_connection(('127.0.0.1', self.local), timeout=0.2).close(); self.t_accept = time.time(); break
            except OSError: time.sleep(0.02)
        if self.t_accept is None: self.close(); raise RuntimeError('port never accepted')
        # the probe above opened and closed a data channel; give the plugin a moment
        self.plugin = children(self.proc.pid)
    def open_time(self): return self.t_accept - self.t0
    def plugin_pids(self): return children(self.proc.pid)
    def connect(self):
        c = socket.create_connection(('127.0.0.1', self.local)); c.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1); return c
    def close(self):
        for p in self.plugin_pids():
            try: os.kill(p, signal.SIGINT)
            except OSError: pass
        try: self.proc.wait(timeout=8)
        except subprocess.TimeoutExpired:
            for p in self.plugin_pids():
                try: os.kill(p, signal.SIGKILL)
                except OSError: pass
            self.proc.kill(); self.proc.wait()
def cpu_client(pids, secs):
    tck = os.sysconf('SC_CLK_TCK')
    def rd(p):
        try: f = open(f'/proc/{p}/stat').read().rsplit(')', 1)[1].split(); return int(f[11]) + int(f[12])
        except Exception: return None
    a = {p: rd(p) for p in pids}; t = time.time(); time.sleep(secs); dt = time.time() - t
    return {p: round(100.0 * (rd(p) - a[p]) / tck / dt, 1) for p in pids if a[p] is not None and rd(p) is not None}
def cpu_box(secs):
    return subprocess.check_output(['docker', 'exec', BOX, 'python3', '/tmp/box_cpu.py', str(secs)], text=True, timeout=secs + 30).strip()
def read_line(c):
    b = b''
    while not b.endswith(b'\n'):
        d = c.recv(1)
        if not d: raise EOFError
        b += d
    return b
def hdr(c, s): c.sendall(s.encode() + b'\n')
