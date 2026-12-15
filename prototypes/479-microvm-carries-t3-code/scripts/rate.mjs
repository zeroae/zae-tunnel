// PROTOTYPE #479: small requests at a steady rate, then bursts. usage: EP=.. TOKEN_FILE=.. node rate.mjs <out.json> h1|h2 [quick]
import fs from 'node:fs';
import https from 'node:https';
import { get, get2, h2session, sleep, summary } from './lib.mjs';
const [out, proto, quick] = process.argv.slice(2);
const r = { proto, steps: [], bursts: [] };
const agent = new https.Agent({ keepAlive: true, maxSockets: 256, scheduling: 'fifo' });
let sessions = [];
const fresh = async () => { sessions.forEach((s) => s.close()); sessions = []; if (proto === 'h2') for (let i = 0; i < 3; i++) sessions.push(await h2session()); };
let n = 0;
const one = () => (proto === 'h2' ? get2(sessions[n++ % sessions.length], '/ping', 20000) : get('/ping', agent, 20000));
/** After a refusal: how long until a request passes again. */
async function recovery() {
  const t = performance.now();
  for (let i = 0; i < 150; i++) { const q = await one(); if (q.status === 200) return Math.round(performance.now() - t); await sleep(200); }
  return null;
}
async function step(rate, secs) {
  await fresh();
  const t0 = performance.now(); const ps = [];
  for (let i = 0; i < rate * secs; i++) {
    const at = t0 + (i * 1000) / rate; const wait = at - performance.now(); if (wait > 0) await sleep(wait);
    ps.push(one().then((q) => ({ ...q, at: (at - t0) / 1000 })));
  }
  const rs = await Promise.all(ps);
  const sec = Array.from({ length: secs }, (_, s) => { const x = rs.filter((q) => Math.floor(q.at) === s); return `${x.filter((q) => q.status === 200).length}/${x.length}`; });
  const rec = { rate, secs, ...summary(rs), okPerSecond: sec };
  rec.recoveryMs = rs.some((q) => q.status !== 200) ? await recovery() : 0;
  r.steps.push(rec); console.log(JSON.stringify({ rate, by: rec.by, p50: rec.p50, p95: rec.p95, max: rec.max, sec: sec.join(' '), recoveryMs: rec.recoveryMs }));
}
async function burst(k) {
  await fresh(); for (const s of sessions) await get2(s, '/ping');
  const rs = await Promise.all(Array.from({ length: k }, one));
  const rec = { k, ...summary(rs) }; rec.recoveryMs = rs.some((q) => q.status !== 200) ? await recovery() : 0;
  r.bursts.push(rec); console.log(JSON.stringify({ burst: k, by: rec.by, p50: rec.p50, p95: rec.p95, max: rec.max, recoveryMs: rec.recoveryMs }));
}
if (quick === 'long') { for (const rate of (process.env.RATES || '8,10,12,16,20,30').split(',').map(Number)) { await sleep(20000); await step(rate, 45); } }
else {
  for (const rate of quick ? [20, 40, 80, 160] : [5, 10, 20, 40, 80, 160]) { await sleep(15000); await step(rate, 10); }
  for (const k of [50, 100, 250]) { await sleep(20000); await burst(k); }
}
fs.writeFileSync(out, JSON.stringify(r, null, 1)); process.exit(0);
