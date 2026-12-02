# THROWAWAY. Host side: runs a clientside.py inside the client container, cuts its network, reads box logs.
import os, sys, re, time, json, subprocess, threading, datetime
HERE = os.path.dirname(os.path.abspath(__file__)); RES = os.path.join(HERE, 'results')
os.makedirs(RES, exist_ok=True)
CLIENT = 'zae-tunnel-drop-client'; NET = 'zae-tunnel-drop-net'; CLIENT_IP = '10.211.77.10'
BOX = 'zae-tunnel-sandbox-box'
NODE = os.environ.get('ZT_NODE', 'mi-09cd32c5aaffc9cdb')
ROLE = 'PowerUserPB-zae-tunnel-sandbox-client'
os.environ.setdefault('AWS_PROFILE', 'zeroae-code/ZAEPowerUserAccess')
os.environ['AWS_REGION'] = os.environ['AWS_DEFAULT_REGION'] = 'us-east-1'
def now(): return time.time()
def iso(t=None): return datetime.datetime.fromtimestamp(t or time.time(), datetime.timezone.utc).strftime('%Y-%m-%dT%H:%M:%S.%fZ')
def sh(cmd, check=False, timeout=60):
    r = subprocess.run(cmd, capture_output=True, text=True, errors='replace', timeout=timeout)
    if check and r.returncode: raise RuntimeError(f'{cmd}: {r.stderr}')
    return r
def redact(s):
    s = re.sub(r'\b\d{12}\b', '<account>', s)
    s = re.sub(r'(?i)(token(?:value)?["\']?\s*[:=]\s*["\']?)[A-Za-z0-9+/=_\-%.]{20,}', r'\1<tok>', s)
    s = re.sub(r'(?i)(X-Amz-[A-Za-z-]+=)[^&\s"]+', r'\1<tok>', s)
    s = re.sub(r'[A-Za-z0-9+/=_\-]{80,}', '<tok>', s)
    return s
_acct = None
def assume():
    global _acct
    if not _acct: _acct = sh(['aws', 'sts', 'get-caller-identity', '--query', 'Account', '--output', 'text'], True).stdout.strip()
    out = sh(['aws', 'sts', 'assume-role', '--role-arn', f'arn:aws:iam::{_acct}:role/{ROLE}', '--role-session-name', 'zt-drop',
        '--query', 'Credentials.[AccessKeyId,SecretAccessKey,SessionToken]', '--output', 'text'], True).stdout.split()
    return dict(AWS_ACCESS_KEY_ID=out[0], AWS_SECRET_ACCESS_KEY=out[1], AWS_SESSION_TOKEN=out[2], AWS_DEFAULT_REGION='us-east-1', AWS_REGION='us-east-1')
LEDGER = os.path.join(RES, 'sessions.jsonl')
def ledger(**k):
    with open(LEDGER, 'a') as f: f.write(json.dumps(dict(t=iso(), **k)) + '\n')

# ---- network cut: real packet loss for the client container -------------------------------
def net_cut():
    t = now(); sh(['docker', 'network', 'disconnect', NET, CLIENT], True); return t, now()
def net_restore():
    t = now(); sh(['docker', 'network', 'connect', '--ip', CLIENT_IP, NET, CLIENT], True); return t, now()
def net_ensure():
    r = sh(['docker', 'inspect', CLIENT, '--format', '{{json .NetworkSettings.Networks}}'])
    if NET not in r.stdout: net_restore()
def box(cmd, timeout=60): return sh(['docker', 'exec', BOX, 'sh', '-c', cmd], timeout=timeout)
def pause_box(): return sh(['docker', 'pause', BOX]).returncode
def unpause_box(): return sh(['docker', 'unpause', BOX]).returncode

class BoxLogs:
    """marks line counts of the agent's logs; since() returns what was added"""
    FILES = ['/var/log/amazon/ssm/amazon-ssm-agent.log', '/var/log/amazon/ssm/errors.log']
    def __init__(self):
        self.m = {f: int(box(f'wc -l < {f}').stdout.strip() or 0) for f in self.FILES}
    def since(self):
        out = ''
        for f in self.FILES:
            out += f'===== {f}\n' + box(f'tail -n +{self.m[f] + 1} {f}').stdout
        return out

class Case:
    def __init__(self, name, plugin='1.2.896.0', remote=9000):
        self.name, self.plugin, self.remote = name, plugin, remote
        self.extra_env = {}; self.events = []; self.cv = threading.Condition(); self.proc = None; self.final = None
        self.blog = BoxLogs()
    def start(self, timeout=90):
        env = assume()
        sh(['docker', 'exec', CLIENT, 'rm', '-f', f'/w/out/{self.name}.json'])
        args = ['docker', 'exec', '-i'] + sum([['-e', f'{k}={v}'] for k, v in env.items()], []) + sum([['-e', f'{k}={v}'] for k, v in self.extra_env.items()], []) + ['-e', f'ZT_NODE={NODE}', CLIENT,
            'python3', '/w/clientside.py', self.name, self.plugin, str(self.remote)]
        self.proc = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors='replace', bufsize=1)
        self.t_start = now(); ledger(case=self.name, plugin=self.plugin)
        threading.Thread(target=self._read, daemon=True).start()
        r = self.wait('ready', timeout); return r
    def _read(self):
        for line in self.proc.stdout:
            try: e = json.loads(line)
            except ValueError: e = dict(ev='raw', line=line.strip())
            e['host_t'] = now()
            with self.cv: self.events.append(e); self.cv.notify_all()
    def wait(self, name, timeout=60, after=0, pred=None):
        end = now() + timeout
        with self.cv:
            while True:
                for e in self.events:
                    if e.get('ev') == name and e['host_t'] >= after and (pred is None or pred(e)): return e
                left = end - now()
                if left <= 0: return None
                self.cv.wait(left)
    def cmd(self, s):
        try: self.proc.stdin.write(s + '\n'); self.proc.stdin.flush()
        except (BrokenPipeError, ValueError): pass
    def status(self, timeout=15):
        t = now(); self.cmd('status'); return self.wait('status', timeout, after=t)
    def count(self, name): return sum(1 for e in self.events if e.get('ev') == name)
    def finish(self, timeout=60):
        self.cmd('finish'); f = self.wait('final', timeout)
        try: self.proc.stdin.close()
        except Exception: pass
        self.final = f
        sid = (f or {}).get('session_id') or (self.events and next((e.get('session_id') for e in self.events if e.get('session_id')), None))
        if sid: self.terminated = sh(['aws', 'ssm', 'terminate-session', '--session-id', sid]).returncode == 0
        for ext in ('json', 'aws.log', 'plugin.log'):
            src = f'/w/out/{self.name}.{ext}'
            dst = os.path.join(RES, f'{self.name}.{ext}')
            r = sh(['docker', 'exec', CLIENT, 'cat', src])
            if r.returncode == 0: open(dst, 'w').write(redact(r.stdout))
        open(os.path.join(RES, f'{self.name}.box.log'), 'w').write(redact(self.blog.since()))
        open(os.path.join(RES, f'{self.name}.events.jsonl'), 'w').write(redact('\n'.join(json.dumps(e) for e in self.events)))
        return f
def setup_client():
    sh(['docker', 'exec', CLIENT, 'mkdir', '-p', '/w/out', '/var/log/plugin'], True)
    sh(['docker', 'cp', os.path.join(HERE, 'clientside.py'), f'{CLIENT}:/w/clientside.py'], True)

# ---- the box's agent needs one inotify instance per session; the host's 128 per uid are shared by every
# root process on the machine, and are often used up (see RESULTS.md). Probe the same limit from inside the box.
def inotify_ok():
    r = sh(['docker', 'exec', BOX, 'python3', '/tmp/inotify_probe.py'])
    return r.stdout.startswith('OK')
def wait_inotify(maxwait=240):
    """returns seconds waited, or None if never available. Needs 2 OKs in a row."""
    t = now(); ok = 0
    while now() - t < maxwait:
        ok = ok + 1 if inotify_ok() else 0
        if ok >= 2: return round(now() - t, 1)
        time.sleep(0.5)
    return None
def open_case(name, plugin='1.2.896.0', remote=9000, tries=4):
    """opens a session, retrying (a new session each time) when the box could not start it. returns the Case"""
    for i in range(tries):
        w = wait_inotify()
        c = Case(name if i == 0 else f'{name}-retry{i}', plugin, remote); c.inotify_wait = w
        r = c.start()
        if r and r.get('open_s'): return c
        c.cmd('finish'); c.finish(); ledger(case=c.name, open_failed=True, inotify_wait=w)
    raise RuntimeError('could not open a session after %d tries' % tries)

# ---- fault modes. net: interface removed (docker network disconnect; silent loss, nothing resets)
# drop: iptables DROP both ways (silent loss); reset: outgoing TCP rejected with RST (connections die at once);
# newip: like net, but the network comes back with another address (a client that changed network)
def fault_on(mode):
    if mode in ('net', 'newip'): return net_cut()
    t = now()
    if mode == 'drop': cmds = [['iptables', '-I', 'OUTPUT', '-o', 'eth0', '-j', 'DROP'], ['iptables', '-I', 'INPUT', '-i', 'eth0', '-j', 'DROP']]
    elif mode == 'reset': cmds = [['iptables', '-I', 'OUTPUT', '-o', 'eth0', '-p', 'tcp', '-j', 'REJECT', '--reject-with', 'tcp-reset']]
    for c in cmds: sh(['docker', 'exec', CLIENT] + c, True)
    return t, now()
def fault_off(mode):
    global CLIENT_IP
    t = now()
    if mode == 'net': return net_restore()
    if mode == 'newip':
        sh(['docker', 'network', 'connect', '--ip', '10.211.77.11', NET, CLIENT], True); return t, now()
    sh(['docker', 'exec', CLIENT, 'iptables', '-F'], True); return t, now()
def fault_reset_all():
    sh(['docker', 'exec', CLIENT, 'iptables', '-F']); net_ensure_any()
def net_ensure_any():
    r = sh(['docker', 'inspect', CLIENT, '--format', '{{json .NetworkSettings.Networks}}'])
    if NET not in r.stdout: sh(['docker', 'network', 'connect', '--ip', CLIENT_IP, NET, CLIENT])
