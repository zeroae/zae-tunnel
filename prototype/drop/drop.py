# THROWAWAY. Cases 1 and 2: cut the client container's network for D seconds under a workload.
#   python3 drop.py --plugin 1.2.896.0 --kind idle|down|up|write --cut 2 [--mb 30] [--at 8] [--name x]
# idle : one idle echo connection (no app writes during the gap); a probe is sent 1 s after the network returns
# down / up : bulk transfer (SHA-256 checked) + one idle echo connection; cut starts --at seconds into the transfer
# write : an echo connection writing 64 B every 100 ms through the gap + a second, idle echo connection
import argparse
from hlib import *
ap = argparse.ArgumentParser()
ap.add_argument('--plugin', default='1.2.896.0'); ap.add_argument('--kind', required=True); ap.add_argument('--cut', type=float, required=True)
ap.add_argument('--mb', type=float, default=30); ap.add_argument('--at', type=float, default=8); ap.add_argument('--name'); ap.add_argument('--wait', type=float, default=240); ap.add_argument('--mode', default='net')
a = ap.parse_args()
name = a.name or f'drop-{a.mode}-{a.kind}-{int(a.cut)}s-p{a.plugin}'
def notable(path):
    pats = ['Trying to reconnect', 'Resume Session input', 'ResumeSession', 'reconnect', 'Reach the retry limit', 'Exiting', 'timed out', 'ERROR', 'channel_closed', 'Terminat']
    out = []; counts = {}
    try: lines = open(path, errors='replace').read().splitlines()
    except OSError: return dict(error='no plugin log')
    for l in lines:
        if 'watcher' in l.lower(): continue
        for p in pats:
            if p in l:
                k = re.sub(r'\d+', 'N', l[20:110]); counts[k] = counts.get(k, 0) + 1
                if counts[k] <= 2: out.append(l[:230])
                break
    return dict(counts=sorted(counts.items(), key=lambda kv: -kv[1])[:12], first=out[:40])
setup_client(); fault_reset_all()
c = open_case(name, a.plugin)
rec = dict(case=name, plugin=a.plugin, kind=a.kind, mode=a.mode, cut_s=a.cut, open_s=c.events[-1].get('open_s'), session_id=c.events[-1].get('session_id'), inotify_wait=c.inotify_wait)
n = int(a.mb * 1e6) // 1024 * 1024
c.cmd('echo a idle'); c.wait('echo_started', 20)
if a.kind == 'write': c.cmd('echo w steady 0.1'); c.wait('echo_started', 20, after=now() - 1)
if a.kind in ('down', 'up'): c.cmd(f'{a.kind} {n}'); c.wait('bulk_started', 10)
time.sleep(a.at if a.kind != 'idle' and a.kind != 'write' else 5)
rec['cut_begin'] = now(); t_a, t_b = fault_on(a.mode); rec['cut_call'] = (t_a, t_b)
time.sleep(max(0, a.cut - (now() - t_b)))
r_a, r_b = fault_off(a.mode); rec['restore_call'] = (r_a, r_b)
rec['gap_s'] = round(r_a - t_b, 2)   # time with the interface actually absent
t_up = r_b
if a.kind in ('idle', 'write'):
    time.sleep(1.0); c.cmd('probe a'); tp = now()
    p = c.wait('probe_done', a.wait, after=tp); rec['probe_a_rtt_s'] = p and round(p['rtt'], 2); rec['probe_a_sent_after_restore_s'] = round(tp - t_up, 2)
    time.sleep(2)
    if a.kind == 'write':
        st = c.status(); rec['status_after'] = st
elif a.kind in ('down', 'up'):
    c.wait('bulk_done', a.wait, after=0, pred=None) if c.count('bulk_done') == 0 else None
    end = now() + a.wait; last_b = -1; last_move = now()
    while now() < end and c.count('bulk_done') + c.count('bulk_error') == 0:
        time.sleep(2); s_ = c.status(5)
        b_ = s_['bulk'][0]['bytes'] if s_ else last_b
        if b_ != last_b: last_b, last_move = b_, now()
        if now() - last_move > 50: rec['gave_up_waiting_no_progress_s'] = 50; break
    c.cmd('probe a'); tp = now(); p = c.wait('probe_done', 30, after=tp); rec['probe_a_rtt_s'] = p and round(p['rtt'], 2)
st = c.status(); rec['status'] = st
f = c.finish()
rec['final'] = {k: f.get(k) for k in ('aws_rc', 'aws_alive_at_finish', 'echo', 'bulk', 'session_id')} if f else None
if f and a.kind in ('down', 'up'):
    b = f['bulk'][0]
    # recovery: the stall that contains the cut ends when bytes move again
    st_ = [s for s in b['stalls_gt1s'] if s[0] >= rec['cut_begin'] - 2 and s[0] <= t_up]
    rec['stall_start_after_cut_s'] = round(st_[0][0] - rec['cut_begin'], 2) if st_ else None
    rec['stall_len_s'] = st_[0][1] if st_ else None
    rec['bytes_move_again_after_restore_s'] = round(st_[0][0] + st_[0][1] - t_up, 2) if st_ else None
rec['plugin_log'] = notable(os.path.join(RES, f'{name}.plugin.log'))
rec['box_log_errors'] = [l[:200] for l in open(os.path.join(RES, f'{name}.box.log'), errors='replace').read().splitlines() if ' ERROR ' in l or 'Reconnect' in l or 'reconnect' in l][:15]
log_path = os.path.join(RES, 'cases.jsonl'); open(log_path, 'a').write(json.dumps(rec) + '\n')
print(json.dumps({k: v for k, v in rec.items() if k not in ('plugin_log', 'box_log_errors')}, indent=1)[:2500])
print(json.dumps(rec['plugin_log'].get('counts')), '\n'.join(rec['box_log_errors'][:6]))
