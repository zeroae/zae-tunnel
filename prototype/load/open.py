# THROWAWAY. Session-open time: python3 open.py [runs]
import sys, time, json, subprocess, statistics
from lib import *
runs = int(sys.argv[1]) if len(sys.argv) > 1 else 6; rows = []
for i in range(runs):
    env, asm = assume()
    t = time.time(); subprocess.check_output(['aws', 'ssm', 'describe-instance-information', '--filters', 'Key=tag:zae-tunnel,Values=sandbox', '--query', 'InstanceInformationList[0].InstanceId', '--output', 'text'], text=True)
    lookup = time.time() - t
    s = Session(env, tag='open')
    c = s.connect(); hdr(c, 'ECHO'); t1 = time.time(); c.sendall(b'x'); c.recv(1); t_first = time.time() - t1
    r = dict(run=i, **{k: round(v, 3) for k, v in asm.items()}, lookup_node=round(lookup, 3), startsession_to_port_accepts=round(s.open_time(), 3),
        first_byte_after_connect=round(t_first, 3), total_start_to_first_byte=round(sum(asm.values()) + lookup + s.open_time() + 0.0 + t_first, 3))
    c.close(); s.close(); rows.append(r); print(json.dumps(r)); log('open.jsonl', r)
for k in ['assume_role', 'get_caller_identity', 'lookup_node', 'startsession_to_port_accepts', 'first_byte_after_connect']:
    v = [r[k] for r in rows]; print(k, 'median', statistics.median(v), 'min', min(v), 'max', max(v))
