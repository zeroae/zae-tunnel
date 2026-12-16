// PROTOTYPE #480: what the upgrade's status call costs. With the machine up, 30 WebSocket handshakes while
// the store says asleep (the function asks the waker) and 30 while it says awake (it asks nothing).
import fs from 'node:fs';
import WebSocket from '../work/node/node_modules/ws/wrapper.mjs';
import { url, SECRET, aws, CFG, putAwake, sleep, direct, load } from './lib.mjs';
aws('ec2', 'start-instances', '--instance-ids', CFG.InstanceId);
for (let i = 0; i < 40; i++) { try { if ((await direct('probe', '/__health')).ok) break; } catch {} await sleep(2000); }
const open = () => new Promise((res) => {
  const t = performance.now();
  const w = new WebSocket(url('probe', '/ws').replace('https', 'wss'), { headers: { cookie: `__Host-proto480=${SECRET}`, origin: url('probe', '') } });
  let how;
  w.on('upgrade', (r) => (how = r.headers['x-proto-how']));
  w.on('open', () => { res({ ms: Math.round(performance.now() - t), how }); w.close(); });
  w.on('unexpected-response', (q, r) => { res({ ms: Math.round(performance.now() - t), status: r.statusCode, how: r.headers["x-proto-how"], waker: r.headers["x-waker"]?.slice(0, 80), x: r.headers["x-cache"] }); q.destroy(); });
  w.on('error', (e) => res({ error: e.message }));
});
const out = {};
for (const v of ['0', '1']) {
  putAwake(v); await sleep(35000); await open();
  const rows = []; for (let i = 0; i < 30; i++) { rows.push(await open()); await sleep(1000); }
  const ms = rows.filter((r) => r.ms && !r.status).map((r) => r.ms).sort((a, b) => a - b);
  const how = {}; for (const r of rows) { const k = r.status ?? r.how ?? r.error ?? 'direct'; how[k] = (how[k] || 0) + 1; }
  out['store' + v] = { n: rows.length, opened: ms.length, p50: ms[Math.floor(ms.length / 2)], p90: ms[Math.floor(ms.length * 0.9)], max: ms.at(-1), how, load: load(), rows };
  console.log(v, JSON.stringify({ ...out['store' + v], rows: undefined }));
}
fs.writeFileSync(process.argv[2], JSON.stringify(out));
