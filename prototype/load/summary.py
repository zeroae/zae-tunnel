# THROWAWAY. Prints the tables RESULTS.md quotes, from results/*.jsonl
import json, statistics, collections
L = lambda f: [json.loads(l) for l in open('results/' + f)]
g = collections.defaultdict(list)
for r in L('bw.jsonl'):
    if r['label'] != 'trial': g[(r['dir'], r['conns'], r['sessions'])].append(r)
print('BANDWIDTH dir conns sessions runs | steady MB/s | overall MB/s | per-conn MB/s | all sha ok')
for k, v in sorted(g.items()):
    st = [r['steady_MBps'] for r in v]; ov = [r['overall_MBps'] for r in v]
    print(k, len(v), '|', st, '|', ov, '|', [r['per_conn_MBps'] for r in v][0], '|', all(r['all_ok'] for r in v))
print('LATENCY'); [print(r['mode'], 'n', r['n'], 'median', r['median_ms'], 'p95', r['p95_ms'], 'p99', r['p99_ms'], 'max', r['max_ms'], 'bulk', r['bulk_MBps']) for r in L('lat.jsonl')]
print('OPEN'); [print(r) for r in L('open.jsonl')]
s = L('sessions.jsonl'); b = L('bytes.jsonl')
print('SESSIONS', len(s), s[0]['t'], s[-1]['t']); print('BYTES GB', sum(x['n'] for x in b) / 1e9, {d: sum(x['n'] for x in b if x['dir'] == d) / 1e9 for d in ('box->client', 'client->box')})
