// PROTOTYPE #480: adds the waker's side to WebSocket wakes afterwards (its log lines arrive late).
import fs from 'node:fs';
import { parts } from './lib.mjs';
import { wakerLines } from './logs.mjs';
const f = process.argv[2];
const rs = fs.readFileSync(f, 'utf8').trim().split('\n').map(JSON.parse);
for (const r of rs) {
  if (r.error) continue;
  const lines = wakerLines(r.t0 - 1).filter((l) => l.t0 < r.end);
  r.wakers = lines.map((l) => ({ t0: +(l.t0 - r.t0).toFixed(2), state: l.state, started: !!l.startCall, ok: l.ok, upgrade: l.upgrade, how: l.how, t1: +(l.t1 - r.t0).toFixed(2) }));
  r.parts = parts(lines.find((l) => l.startCall && l.healthy), r.t0, r.end);
}
fs.writeFileSync(f, rs.map((r) => JSON.stringify(r)).join('\n') + '\n');
