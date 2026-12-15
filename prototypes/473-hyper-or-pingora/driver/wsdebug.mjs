import { stack, HOSTS } from './lib.mjs';
import WS from 'ws';
const kind = process.argv[2];
const s = await stack(kind, { probe: true });
const { key } = await s.mint(HOSTS.probe);
await new Promise((res) => {
  const w = new WS(`ws://127.0.0.1:${s.port}/ws`, { headers: { host: HOSTS.probe, cookie: `__Host-zae=${key}`, origin: `https://${HOSTS.probe}:28443` } });
  w.on('open', () => { console.log('open'); w.on('message', (m) => { console.log('msg', String(m).slice(0, 60)); w.close(); res(); }); });
  w.on('unexpected-response', (q, r) => { let b = ''; r.on('data', (d) => b += d); r.on('end', () => { console.log('unexpected', r.statusCode, r.headers, b.slice(0, 200)); res(); }); });
  w.on('error', (e) => { console.log('error', e.message); res(); });
});
await s.stop();
