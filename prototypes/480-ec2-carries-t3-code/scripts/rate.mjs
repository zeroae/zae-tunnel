// PROTOTYPE #480: small GETs of the probe's page at a steady rate through the public name, 10 s a step,
// over kept-alive HTTP/1.1. Stops climbing once a step fails over 2% or its 95th passes 1 s.
import fs from 'node:fs';
import https from 'node:https';
import { url, SECRET, sleep, sampler } from './browser.mjs';
const [out, ...rates] = process.argv.slice(2);
const agent = new https.Agent({ keepAlive: true, maxSockets: 600 });
const get = () => new Promise((res) => {
  const t = performance.now();
  const q = https.get(url('probe', '/'), { agent, headers: { 'x-proto-secret': SECRET }, timeout: 15000 }, (r) => { r.resume(); r.on('end', () => res({ s: r.statusCode, ms: performance.now() - t })); });
  q.on('timeout', () => q.destroy(new Error('timeout'))); q.on('error', (e) => res({ s: e.code || e.message, ms: performance.now() - t }));
});
const all = [];
for (const rate of rates.map(Number)) {
  const stop = sampler(); const ps = []; const t0 = performance.now();
  for (let i = 0; i < rate * 10; i++) { const wait = t0 + (i * 1000) / rate - performance.now(); if (wait > 0) await sleep(wait); ps.push(get()); }
  const rs = await Promise.all(ps); const took = (performance.now() - t0) / 1000;
  const ms = rs.filter((r) => r.s === 200).map((r) => r.ms).sort((a, b) => a - b); const by = {}; for (const r of rs) by[r.s] = (by[r.s] || 0) + 1;
  const p = (x) => Math.round(ms[Math.min(ms.length - 1, Math.floor(x * ms.length))]);
  const rec = { rate, sent: rs.length, ok: ms.length, by, p50: p(0.5), p95: p(0.95), max: p(1), took: +took.toFixed(1), machine: await stop() };
  all.push(rec); console.log(JSON.stringify(rec)); fs.writeFileSync(out, JSON.stringify(all, null, 1));
  if (rs.length - ms.length > rs.length * 0.02 || rec.p95 > 1000) break;
  await sleep(8000);
}
agent.destroy();
