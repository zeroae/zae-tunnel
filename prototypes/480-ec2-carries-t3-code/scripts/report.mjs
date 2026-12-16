// PROTOTYPE #480: the wake tables, from results/wake-*.jsonl. node report.mjs <file> [...]
import fs from 'node:fs';
const q = (a, p) => { const s = [...a].sort((x, y) => x - y); return p === 50 && s.length % 2 === 0 ? +((s[s.length / 2 - 1] + s[s.length / 2]) / 2).toFixed(2) : s[Math.ceil((p / 100) * s.length) - 1]; };
for (const f of process.argv.slice(2)) {
  const rs = fs.readFileSync(f, 'utf8').trim().split('\n').map(JSON.parse), ok = rs.filter((r) => !r.error);
  const col = (g) => { const a = ok.map(g).filter((x) => x !== undefined && x !== null); return a.length ? `${q(a, 50)} / ${q(a, 90)} / ${Math.max(...a)}` : '-'; };
  console.log(`\n${f}: ${ok.length}/${rs.length} ok, past 30 s: ${ok.filter((r) => r.total > 30).length}; load ${Math.min(...rs.map((r) => r.load))}-${Math.max(...rs.map((r) => r.load))}`);
  console.log('  total', col((r) => r.total));
  for (const k of ['noticing', 'startCall', 'ec2', 'boot', 'firstSession', 'sessionOpen', 'back']) console.log('  ' + k, col((r) => r.parts?.[k]));
  if (ok[0]?.app) console.log('  app once and whole:', ok.filter((r) => r.app.times === 1 && r.app.whole).length + '/' + ok.length);
  for (const r of rs) if (r.error || r.total > 30) console.log('  !', r.i, r.total ?? r.error, JSON.stringify(r.parts));
}
