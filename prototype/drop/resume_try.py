# THROWAWAY. Runs INSIDE the client container. Resumes a session id by hand and drives the plugin the way the CLI does.
#   resume_try.py SESSION_ID PLUGIN_VERSION [n_resume_calls] [--run]
# Prints one JSON line: fingerprints (sha256 prefix, never the values) of StreamUrl/TokenValue per ResumeSession call,
# the shape of the StreamUrl (query keys), and with --run: starts the plugin with the last response, waits for the
# local port, opens an ECHO connection and tries one 64-byte round trip.
import sys, os, json, subprocess, hashlib, time, socket, re
sid, pv = sys.argv[1], sys.argv[2]; ncalls = int(sys.argv[3]) if len(sys.argv) > 3 else 1; run = '--run' in sys.argv
NODE = os.environ['ZT_NODE']
def fp(x): return hashlib.sha256(x.encode()).hexdigest()[:10]
out = dict(calls=[]); last = None
for i in range(ncalls):
    t = time.time(); r = subprocess.run(['aws', 'ssm', 'resume-session', '--session-id', sid, '--output', 'json'], capture_output=True, text=True)
    d = dict(i=i, secs=round(time.time() - t, 2), rc=r.returncode)
    if r.returncode == 0:
        j = json.loads(r.stdout); last = j
        u = j['StreamUrl']; q = u.split('?', 1)[1] if '?' in u else ''
        d.update(url_fp=fp(u), token_fp=fp(j['TokenValue']), token_len=len(j['TokenValue']), url_base=u.split('?')[0].replace(sid, '<sid>'),
                 url_query_keys=[kv.split('=')[0] for kv in q.split('&')], url_query_nonsecret={kv.split('=')[0]: kv.split('=', 1)[1] for kv in q.split('&') if kv.split('=')[0] in ('role', 'cell-number', 'stream')})
    else: d['stderr'] = r.stderr[-300:]
    out['calls'].append(d); time.sleep(1)
if run and last:
    local = 18123; open('/var/log/plugin/plugin.log', 'w').close()
    env = dict(os.environ, AWS_SSM_START_SESSION_RESPONSE=json.dumps(last), PATH=f'/opt/plugin/{pv}:' + os.environ['PATH'])
    req = json.dumps(dict(Target=NODE, DocumentName='AWS-StartPortForwardingSession', Parameters=dict(portNumber=['9000'], localPortNumber=[str(local)])))
    p = subprocess.Popen(['session-manager-plugin', 'AWS_SSM_START_SESSION_RESPONSE', 'us-east-1', 'StartSession', '', req, 'https://ssm.us-east-1.amazonaws.com'],
                         env=env, stdout=open('/w/out/resume-plugin.out', 'w'), stderr=subprocess.STDOUT)
    t0 = time.time(); acc = None
    while time.time() < t0 + 20:
        if p.poll() is not None: break
        try: socket.create_connection(('127.0.0.1', local), timeout=0.3).close(); acc = time.time() - t0; break
        except OSError: time.sleep(0.1)
    out['plugin'] = dict(exit_code=p.poll(), port_accepting_after_s=acc and round(acc, 2))
    if acc:
        try:
            c = socket.create_connection(('127.0.0.1', local), timeout=5); c.sendall(b'ECHO\n'); c.settimeout(15); t = time.time(); c.sendall(b'x' * 64)
            got = b''
            while len(got) < 64:
                dd = c.recv(64 - len(got))
                if not dd: break
                got += dd
            out['plugin']['echo'] = dict(ok=len(got) == 64, secs=round(time.time() - t, 2))
        except Exception as e: out['plugin']['echo'] = dict(ok=False, error=repr(e), secs=round(time.time() - t, 2))
    time.sleep(2); out['plugin']['exit_code_after'] = p.poll()
    if p.poll() is None: p.kill()
    subprocess.run(['cp', '/var/log/plugin/plugin.log', '/w/out/resume-plugin.log'])
print(json.dumps(out))
