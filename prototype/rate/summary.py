# THROWAWAY: tables from results/runs.jsonl, results/lat.jsonl, results/sessions.jsonl, results/bytes.jsonl. usage: python3 summary.py [per-second label ...]
import json, sys, collections
R = [json.loads(l) for l in open('results/runs.jsonl')]
def per_second(r, i=0):
    s = r['samples'][i]; out = []; last = 0; nxt = 1.0
    for t, b in s:
        if t >= nxt: out.append(round((b - last) / 1e6, 1)); last = b; nxt += 1.0
    if s and s[-1][1] > last: out.append(round((s[-1][1] - last) / 1e6, 1))
    return out
print('| label | client | server | dir | MB | payload | sessions | seconds | MB/s per session | MB/s total | ok | longest pause s | note |'); print('|---|---|---|---|---|---|---|---|---|---|---|---|---|')
for r in R:
    print(f"| {r['label']} | {r['client']} | {r['server']} | {r['dir']} | {r['mb']} | {r['payload']} | {r['sessions']} | {r['seconds']} | {r['MBps_per_session']} | {r['MBps_total']} | {r['ok']} | {r.get('longest_pause_s')} | {r['note'][:60]} |")
want = sys.argv[1:]
if want:
    print()
    for r in R:
        if r['label'] in want:
            ps = per_second(r)
            if r['dir'] == 'up' and r.get('sink'):
                pts = [(float(x[1]), int(x[2])) for x in r['sink'] if x[0] in 'PE']
                t0 = float(next(x[1] for x in r['sink'] if x[0] == 'S')); sec = []; last = 0; nxt = t0 + 1
                for t, b in pts:
                    if t >= nxt: sec.append(round((b - last) / 1e6, 2)); last = b; nxt += 1
                ps = sec
            print(f"{r['label']} {r['dir']} {r['mb']} MB ok={r['ok']} MB/s per second (receiving end{' = sink log' if r['dir']=='up' else ''}):", ps)
print('\nsessions:', sum(1 for _ in open('results/sessions.jsonl')), ' first:', json.loads(open('results/sessions.jsonl').readline())['t'], ' last:', [json.loads(l) for l in open('results/sessions.jsonl')][-1]['t'])
print('bytes planned (GB):', round(sum(json.loads(l)['n'] for l in open('results/bytes.jsonl')) / 1e9, 2))
