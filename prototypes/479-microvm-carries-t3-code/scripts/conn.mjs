// PROTOTYPE #479: how many idle WebSockets one MicroVM takes, and what still passes while they are open.
// usage: EP=<endpoint> TOKEN_FILE=<file> node conn.mjs <out.json> [max=200]
import fs from 'node:fs';
import { get, get2, h2session, wsOpen, echo, sleep, summary, pct } from './lib.mjs';
const [out, max = '200'] = process.argv.slice(2);
const pace = Number(process.env.PACE || 0), after = Number(process.env.AFTER || 0); // ms between opens; ms waited after a refusal
const r = { before: (await get('/stats')).body, opened: 0, firstRefusal: null, refused: [] };
const socks = [];
let misses = 0;
// a small message on every socket each 10 s, as an untouched T3 Code tab sends, so that none is closed for silence
const keep = setInterval(() => { for (const x of socks) if (x.readyState === 1) x.send('k'); }, Number(process.env.KEEP || 10000));
for (let i = 1; i <= Number(max) && misses < 10; i++) {
  if (pace) await sleep(pace);
  const o = await wsOpen();
  if (o.ok) { socks.push(o.ws); misses = 0; } else {
    misses++; const rec = { at: i, open: socks.length, status: o.status, headers: o.headers, body: o.body, error: o.error, ms: Math.round(o.ms) };
    r.refused.push(rec); r.firstRefusal ??= rec; if (after) await sleep(after);
  }
}
r.opened = socks.length;
r.openMs = { p50: pct(socks.map((s) => s.ms), 50), max: pct(socks.map((s) => s.ms), 100) };
const alive = async () => ({ echo: (await Promise.all(socks.map((s) => echo(s)))).filter(Boolean).length, of: socks.length, closed: [...new Set(socks.map((s) => s.closedWith).filter(Boolean))] });
r.aliveAfter = await alive();
r.serverOpenAfterOpening = (await get('/stats')).body.slice(0, 40);
// ordinary requests while they are open: HTTP/1.1, one connection each, then one HTTP/2 connection.
const h1 = []; for (let i = 0; i < 10; i++) h1.push(await get('/ping'));
r.h1While = summary(h1);
r.statsWhile = (await get('/stats')).body;
try {
  const s = await h2session();
  r.h2settings = s.remoteSettings;
  const h2 = []; for (let i = 0; i < 10; i++) h2.push(await get2(s, '/ping'));
  r.h2While = summary(h2); s.close();
} catch (e) { r.h2While = { error: e.code || e.message }; }
await sleep(20000);
r.alive20sLater = await alive();
for (const s of socks) s.close();
await sleep(3000);
r.afterClose = (await get('/stats')).body;
const again = await wsOpen(); r.openAfterClose = again.ok ? 'open' : again.status; again.ws?.close();
fs.writeFileSync(out, JSON.stringify(r, null, 1));
console.log(JSON.stringify({ ...r, refused: r.refused.length }, null, 1));
process.exit(0);
