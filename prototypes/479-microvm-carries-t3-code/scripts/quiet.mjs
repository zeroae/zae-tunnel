// PROTOTYPE #479: how long a WebSocket with nothing on it lasts, and whether protocol pings count.
// usage: EP=.. TOKEN_FILE=.. node quiet.mjs <out.json> [seconds=200]
import fs from 'node:fs';
import { wsOpen, sleep, get } from './lib.mjs';
const [out, secs = '200'] = process.argv.slice(2);
const t0 = Date.now(); const r = {};
async function one(name, tick) {
  const o = await wsOpen(); if (!o.ok) { r[name] = { refused: o.status }; return; }
  r[name] = { closedAt: null };
  o.ws.on('close', (c) => { r[name] = { closedAt: (Date.now() - t0) / 1000, code: c }; });
  if (tick) { const t = setInterval(() => (o.ws.readyState === 1 ? tick(o.ws) : clearInterval(t)), 30000); }
}
await one('silent'); await one('silent2');
await one('ping30s', (w) => w.ping());
await one('message30s', (w) => w.send('k'));
await sleep(Number(secs) * 1000);
r.serverStats = (await get('/stats')).body.slice(0, 30);
fs.writeFileSync(out, JSON.stringify(r, null, 1)); console.log(JSON.stringify(r)); process.exit(0);
