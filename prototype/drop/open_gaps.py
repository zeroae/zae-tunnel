# THROWAWAY. Case 8: open sessions with AWS's own client at gaps of 1, 5, 15, 60 s (gap = from the end of the previous
# session to the start of the next), interleaved round-robin, N rounds. No pre-check of the box: raw behaviour.
# For each: did the local port accept within 20 s, what the client printed, whether the box could create its inotify
# instance (probe just before), and what the box's agent logged.
import sys
from hlib import *
rounds = int(sys.argv[1]) if len(sys.argv) > 1 else 6; plugin = sys.argv[2] if len(sys.argv) > 2 else '1.2.896.0'
gaps = [1, 5, 15, 60]
setup_client(); fault_reset_all()
out = os.path.join(RES, 'open_gaps.jsonl')
for r in range(rounds):
    for g in gaps:
        time.sleep(g)
        pre = inotify_ok()
        c = Case(f'open-g{g}-r{r}', plugin); c.extra_env = {'ZT_OPEN_TIMEOUT': '20'}
        t0 = now(); e = c.start(timeout=60)
        rec = dict(gap=g, round=r, inotify_ok_before=pre, open_s=e and e.get('open_s'))
        if e and e.get('open_s'):
            c.cmd('echo a idle'); ec = c.wait('echo_started', 15); rec['echo_ok'] = bool(ec and ec.get('ready'))
            c.cmd('probe a'); p = c.wait('probe_done', 10, after=now() - 0.5); rec['rtt'] = p and p['rtt']
        else:
            time.sleep(3); st = c.status(); rec['aws_rc_20s_later'] = st and st.get('aws_rc'); rec['plugin_alive'] = st and st.get('plugin_pids')
        f = c.finish()
        bl = open(os.path.join(RES, f'{c.name}.box.log'), errors='replace').read()
        rec['box_inotify_error'] = 'too many open files' in bl; rec['box_port_plugin_missing'] = 'Plugin with name Port not found' in bl
        pl = open(os.path.join(RES, f'{c.name}.plugin.log'), errors='replace').read()
        rec['plugin_log_close1000'] = 'close 1000' in pl; rec['plugin_resume_failed'] = pl.count('Resume Session failed')
        rec['plugin_log_error_lines'] = [l[20:200] for l in pl.splitlines() if ' ERROR ' in l and 'watcher' not in l.lower()][:3]
        open(out, 'a').write(json.dumps(rec) + '\n'); print(json.dumps(rec)[:400], flush=True)
