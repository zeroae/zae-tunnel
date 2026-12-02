# THROWAWAY. Case 3: kill AWS's client mid-transfer, resume the same session id by hand.
import sys
from hlib import *
plugin = sys.argv[1] if len(sys.argv) > 1 else '1.2.896.0'; name = f'killresume-p{plugin}'
def box_conns():
    r = box("awk 'NR>1 && $4==\"01\" {split($2,a,\":\"); split($3,b,\":\"); if (a[2]==\"2328\" || b[2]==\"2328\") n++} END{print n+0}' /proc/net/tcp /proc/net/tcp6")
    return r.stdout.strip()
setup_client(); fault_reset_all(); unpause_box()
c = open_case(name, plugin); sid = c.events[-1]['session_id']
rec = dict(case=name, plugin=plugin, session_id=sid)

c.cmd('echo a idle'); c.wait('echo_started', 20); c.cmd(f'down {30 * 1024 * 1024}'); c.wait('bulk_started', 10); time.sleep(6)
rec['box_conns_to_app_before_kill'] = box_conns()
rec['kill_t'] = now(); c.cmd('killclient'); k = c.wait('killed', 10); time.sleep(2)
rec['box_conns_2s_after_kill'] = box_conns()
time.sleep(10); rec['box_conns_12s_after_kill'] = box_conns()
env = assume(); envargs = sum([['-e', f'{k_}={v}'] for k_, v in env.items()], []) + ['-e', f'ZT_NODE={NODE}']
def run(extra):
    r = sh(['docker', 'exec'] + envargs + [CLIENT, 'python3', '/w/resume_try.py', sid, plugin] + extra, timeout=120)
    try: return json.loads(r.stdout.strip().splitlines()[-1])
    except Exception: return dict(raw=r.stdout[-500:], err=r.stderr[-500:])
rec['resume_calls'] = run(['3'])
rec['box_conns_after_resume_calls'] = box_conns()
rec['resume_run_A'] = run(['1', '--run'])
rec['box_conns_after_run_A'] = box_conns()
for src, dst in (('resume-plugin.log', f'{name}.resume-plugin.log'), ('resume-plugin.out', f'{name}.resume-plugin.out')):
    r = sh(['docker', 'exec', CLIENT, 'cat', f'/w/out/{src}']); open(os.path.join(RES, dst), 'w').write(redact(r.stdout))
f = c.finish()
rec['bulk_at_kill'] = (c.events and [e for e in c.events if e.get('ev') == 'killed'][:1])
rec['box_log_lines'] = [l[:230] for l in open(os.path.join(RES, f'{name}.box.log'), errors='replace').read().splitlines() if any(k in l for k in ('ERROR', 'econnect', 'sequence', 'Sequence', 'handshake', 'Handshake', 'cancel', 'Closing'))][:25]
open(os.path.join(RES, 'killresume.jsonl'), 'a').write(json.dumps(rec) + '\n'); print(json.dumps(rec, indent=1)[:4000])
