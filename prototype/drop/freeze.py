# THROWAWAY. Case 6: freeze the box (docker pause) for P seconds during an upload/download; always unpauses.
#   python3 freeze.py --pause 15 --kind up [--mb 30] [--plugin V]
import argparse
from hlib import *
ap = argparse.ArgumentParser(); ap.add_argument('--pause', type=float, required=True); ap.add_argument('--kind', default='up')
ap.add_argument('--mb', type=float, default=30); ap.add_argument('--plugin', default='1.2.896.0'); ap.add_argument('--at', type=float, default=8)
a = ap.parse_args(); name = f'freeze-{a.kind}-{int(a.pause)}s-p{a.plugin}'
setup_client(); fault_reset_all(); unpause_box()
c = open_case(name, a.plugin); n = int(a.mb * 1e6) // 1024 * 1024
rec = dict(case=name, kind=a.kind, pause_s=a.pause, plugin=a.plugin, session_id=c.events[-1].get('session_id'))
c.cmd('echo a idle'); c.wait('echo_started', 20); c.cmd(f'{a.kind} {n}'); c.wait('bulk_started', 10)
try:
    time.sleep(a.at); s0 = c.status(5); rec['bytes_at_pause'] = s0['bulk'][0]['bytes'] if s0 else None
    rec['pause_t'] = now(); pause_box(); time.sleep(a.pause)
finally:
    unpause_box(); rec['unpause_t'] = now()
t_un = rec['unpause_t']; last_b = -1; last_move = now(); end = now() + 150
while now() < end and c.count('bulk_done') + c.count('bulk_error') == 0:
    time.sleep(2); s_ = c.status(5); b_ = s_['bulk'][0]['bytes'] if s_ else last_b
    if b_ != last_b: last_b, last_move = b_, now()
    if now() - last_move > 45: rec['wedged_no_progress_45s'] = True; break
rec['bulk_done'] = c.count('bulk_done') > 0
c.cmd('probe a'); tp = now(); p = c.wait('probe_done', 20, after=tp); rec['probe_a_rtt_s'] = p and round(p['rtt'], 2)
rec['server_status_before_end'] = sh(['aws', 'ssm', 'describe-sessions', '--state', 'Active', '--filters', f"key=SessionId,value={rec['session_id']}", '--query', 'Sessions[].Status', '--output', 'text']).stdout.strip()
rec['status'] = c.status(5)
f = c.finish(); rec['final_bulk'] = f and f['bulk']
rec['plugin_log_errors'] = [l[:210] for l in open(os.path.join(RES, f'{name}.plugin.log'), errors='replace').read().splitlines() if (' ERROR ' in l or 'reconnect' in l.lower()) and 'watcher' not in l.lower()][:14]
rec['box_log_errors'] = [l[:230] for l in open(os.path.join(RES, f'{name}.box.log'), errors='replace').read().splitlines() if ' ERROR ' in l or 'econnect' in l or 'Unable' in l][:14]
open(os.path.join(RES, 'freeze.jsonl'), 'a').write(json.dumps(rec) + '\n'); print(json.dumps({k: v for k, v in rec.items() if k not in ('status',)}, indent=1)[:3500])
