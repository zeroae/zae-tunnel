# THROWAWAY. Case 7: how long does an idle session live, and does a little traffic reset it?  (one background command)
#   S1 nothing at all after opening; S2 one idle echo connection (one exchange at start);
#   S3 as S2 plus one 64 B echo on that connection at minute 10; S4 as S1 plus one new connection (1 byte, then closed) at minute 10.
import sys
from hlib import *
plugin = '1.2.896.0'; LIMIT = float(sys.argv[1]) if len(sys.argv) > 1 else 36 * 60
setup_client(); fault_reset_all()
cs = {}
for n in ('S1-nothing', 'S2-idle-echo', 'S3-probe-at-10min', 'S4-touch-at-10min'):
    cs[n] = open_case(f'idle-{n}', plugin); print(n, cs[n].events[-1].get('session_id'), iso(), flush=True)
    if n in ('S2-idle-echo', 'S3-probe-at-10min'): cs[n].cmd('echo a idle'); cs[n].wait('echo_started', 20)
t0 = now(); ended = {}; done10 = False
while now() - t0 < LIMIT and len(ended) < len(cs):
    time.sleep(10)
    if not done10 and now() - t0 >= 600:
        done10 = True; cs['S3-probe-at-10min'].cmd('probe a'); cs['S4-touch-at-10min'].cmd('touch'); print('traffic sent at', iso(), flush=True)
    for n, c in cs.items():
        if n in ended: continue
        st = c.status(8)
        if st is None or st.get('aws_rc') is not None or not st.get('plugin_pids'):
            ended[n] = dict(t_end=now(), after_s=round(now() - t0, 1), aws_rc=st and st.get('aws_rc'), status=st and {k: st[k] for k in ('aws_rc', 'plugin_pids', 'echo')}); print(n, 'ENDED', ended[n]['after_s'], flush=True)
for n, c in cs.items():
    sid = c.events[-1].get('session_id'); c.finish()
    h = sh(['aws', 'ssm', 'describe-sessions', '--state', 'History', '--filters', f'key=SessionId,value={sid}', '--output', 'json']).stdout
    try: hist = json.loads(h)['Sessions'][0]; hist = {k: hist.get(k) for k in ('SessionId', 'Status', 'StartDate', 'EndDate', 'Details', 'Reason', 'MaxSessionDuration', 'DocumentName')}
    except Exception: hist = dict(raw=h[:300])
    pl = open(os.path.join(RES, f'idle-{n}.plugin.log'), errors='replace').read().splitlines()
    rec = dict(session=n, plugin=plugin, opened_t=iso(c.t_start), ended=ended.get(n), history=hist, still_alive_at_limit=n not in ended,
               plugin_last_lines=[l[:200] for l in pl if 'watcher' not in l.lower()][-6:])
    open(os.path.join(RES, 'idle_timeout.jsonl'), 'a').write(json.dumps(rec, default=str) + '\n'); print(json.dumps(rec, default=str)[:900])
