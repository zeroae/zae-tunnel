import { stack, HOSTS, recLog, sleep } from './lib.mjs';
import WS from 'ws';
const kind = process.argv[2];
const s = await stack(kind, { probe: true });
const { key } = await s.mint(HOSTS.rec);
await recLog('reset');
await new Promise((res) => {
  const w = new WS(`ws://127.0.0.1:${s.port}/upgrade`, { headers: { host: HOSTS.rec, cookie: `__Host-zae=${key}`, origin: `https://${HOSTS.rec}:28443` } });
  w.on('open', () => { console.log('open'); w.close(); res(); });
  w.on('unexpected-response', (q, r) => { console.log('unexpected', r.statusCode); res(); });
  w.on('error', (e) => { console.log('error', e.message); res(); });
});
await sleep(300);
console.log(JSON.stringify((await recLog()).map((x) => x.raw)));
await s.stop();
