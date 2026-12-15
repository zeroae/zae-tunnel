// PROTOTYPE #479: the exact number of open WebSockets at which ordinary requests, and then upgrades, are refused.
import fs from 'node:fs';
import { get, wsOpen, echo, sleep } from './lib.mjs';
const [out, from = '180', to = '230'] = process.argv.slice(2);
const socks = []; const r = { rows: [], upgradeRefused: [] };
const open = async () => { const o = await wsOpen(); if (o.ok) { socks.push(o.ws); const t = setInterval(() => (o.ws.readyState === 1 ? o.ws.send('k') : clearInterval(t)), 25000); } else r.upgradeRefused.push({ open: socks.length, status: o.status, headers: o.headers, body: o.body }); return o.ok; };
while (socks.length < Number(from)) { await open(); await sleep(120); }
let refusals = 0;
while (socks.length < Number(to) && refusals < 6) {
  await sleep(1200);
  const q = await get('/ping');
  r.rows.push({ open: socks.filter((s) => s.readyState === 1).length, request: q.status });
  if (!(await open())) { refusals++; await sleep(2000); }
}
r.end = { open: socks.filter((s) => s.readyState === 1).length, echo: (await Promise.all(socks.map((x) => echo(x)))).filter(Boolean).length };
fs.writeFileSync(out, JSON.stringify(r, null, 1));
const first = r.rows.find((x) => x.request !== 200);
console.log(JSON.stringify({ lastOk: r.rows.filter((x) => x.request === 200).at(-1), first, end: r.end, upgradeRefused: r.upgradeRefused.length, firstUpgradeRefused: r.upgradeRefused[0] }));
socks.forEach((s) => s.close()); await sleep(1000); process.exit(0);
