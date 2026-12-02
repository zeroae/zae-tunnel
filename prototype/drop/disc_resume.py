# THROWAWAY. Case 5, clean version: how long can a session stay disconnected and still be resumed?
# Open 3 sessions (each with one idle echo connection), kill the client of each (SIGKILL: the WebSocket closes), then after
# 1, 5 and 15 minutes call ResumeSession on that session id and drive the plugin by hand with the response (resume_try.py).
import sys
from hlib import *
plugin = '1.2.896.0'; waits = [int(x) for x in sys.argv[1:]] or [60, 300, 900]
def box_conns():
    r = box("awk 'NR>1 && $4==\"01\" {split($2,a,\":\"); split($3,b,\":\"); if (a[2]==\"2328\" || b[2]==\"2328\") n++} END{print n+0}' /proc/net/tcp /proc/net/tcp6")
    return r.stdout.strip()
setup_client(); sh(['docker', 'cp', os.path.join(HERE, 'resume_try.py'), f'{CLIENT}:/w/resume_try.py']); fault_reset_all()
cs = []
for w in waits:
    c = open_case(f'discres-{w}s', plugin); c.cmd('echo a idle'); c.wait('echo_started', 20)
    sid = next(e['session_id'] for e in c.events if e.get('ev') == 'ready'); c.cmd('killclient'); c.wait('killed', 10); cs.append((w, c, sid, now()))
    print('killed', w, sid, iso(), flush=True)
for w, c, sid, tk in sorted(cs, key=lambda x: x[0]):
    time.sleep(max(0, tk + w - now()))
    rec = dict(case=c.name, wait_s=w, session_id=sid, killed_at=iso(tk), resumed_at=iso(), box_conns_before=box_conns())
    rec['status_before'] = sh(['aws', 'ssm', 'describe-sessions', '--state', 'Active', '--filters', f'key=SessionId,value={sid}', '--query', 'Sessions[].Status', '--output', 'text']).stdout.strip() or 'not Active'
    env = assume(); ea = sum([['-e', f'{k}={v}'] for k, v in env.items()], []) + ['-e', f'ZT_NODE={NODE}']
    r = sh(['docker', 'exec'] + ea + [CLIENT, 'python3', '/w/resume_try.py', sid, plugin, '2', '--run'], timeout=120)
    try: rec['resume'] = json.loads(r.stdout.strip().splitlines()[-1])
    except Exception: rec['resume'] = dict(raw=r.stdout[-400:], err=r.stderr[-400:])
    rec['box_conns_after'] = box_conns()
    rec['status_after'] = sh(['aws', 'ssm', 'describe-sessions', '--state', 'Active', '--filters', f'key=SessionId,value={sid}', '--query', 'Sessions[].Status', '--output', 'text']).stdout.strip() or 'not Active'
    r2 = sh(['docker', 'exec', CLIENT, 'cat', '/w/out/resume-plugin.log']); open(os.path.join(RES, f'{c.name}.resume-plugin.log'), 'w').write(redact(r2.stdout))
    c.finish(); open(os.path.join(RES, 'disc_resume.jsonl'), 'a').write(json.dumps(rec) + '\n'); print(json.dumps(rec)[:1200], flush=True)
