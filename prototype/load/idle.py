# THROWAWAY. Idle timeout: python3 idle.py   (two sessions, no traffic; A holds an idle TCP connection, B has none). Bound 1700 s.
import threading, time, json, select
from lib import *
env, _ = assume(); t0 = time.time(); out = {}
A = Session(env, tag='idle A (conn open)'); B = Session(env, tag='idle B (no conn)'); t_open = time.time()
out['opened_at'] = now()
c = A.connect(); hdr(c, 'ECHO'); c.setblocking(False)
def wait(name, s):
    while time.time() - t_open < 1700:
        if s.proc.poll() is not None: out[name + '_aws_exit_s'] = round(time.time() - t_open, 1); out[name + '_aws_rc'] = s.proc.returncode; out[name + '_output'] = s.proc.stdout.read()[-300:]; return
        time.sleep(1)
def watchconn():
    while time.time() - t_open < 1700:
        r, _, _ = select.select([c], [], [], 1)
        if r:
            try: d = c.recv(10)
            except Exception as e: d = repr(e)
            out['A_conn_event_s'] = round(time.time() - t_open, 1); out['A_conn_event'] = repr(d); return
ths = [threading.Thread(target=wait, args=('A', A)), threading.Thread(target=wait, args=('B', B)), threading.Thread(target=watchconn)]
for t in ths: t.start()
for t in ths: t.join()
out['ended_at'] = now(); out['A_alive_at_end'] = A.proc.poll() is None; out['B_alive_at_end'] = B.proc.poll() is None
A.close(); B.close(); log('idle.jsonl', out); print(json.dumps(out))
