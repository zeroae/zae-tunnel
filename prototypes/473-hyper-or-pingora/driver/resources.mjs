// PROTOTYPE (#473): memory, processor and start time of one edge. Short bursts, one machine, loopback, the stand-in's tunnel (no AWS).
//   node resources.mjs <hyper|pingora>
import fs from 'node:fs';
import { execFileSync, execFile } from 'node:child_process';
import { stack, rss, cpu, threads, sleep, HOSTS, PORTS, work, raw, CRLF } from './lib.mjs';
import WS from 'ws';

const kind = process.argv[2];
const out = { kind, steps: {} };
const hwm = (pid) => Number(/VmHWM:\s+(\d+)/.exec(fs.readFileSync(`/proc/${pid}/status`, 'utf8'))[1]) / 1024;
const s = await stack(kind, { probe: true });
const pid = () => s.edge.pid;
const keyApp = (await s.mint(HOSTS.app)).key, keyProbe = (await s.mint(HOSTS.probe)).key;
const curl = (host, key, p, extra = []) => execFileSync('curl', ['-s', '--max-time', '120', '-H', `Host: ${host}`, '-H', `Cookie: __Host-zae=${key}`, ...extra, `http://127.0.0.1:${s.port}${p}`], { encoding: 'buffer', maxBuffer: 1 << 30 });
const step = async (name, fn) => {
  const c0 = cpu(pid()), w0 = Date.now(); const info = await fn(); const w1 = Date.now();
  out.steps[name] = { wallS: +((w1 - w0) / 1000).toFixed(2), cpuS: +(cpu(pid()) - c0).toFixed(2), rssMB: +rss(pid()).toFixed(1), peakRssMB: +hwm(pid()).toFixed(1), threads: threads(pid()), ...info };
  console.log(kind, name, JSON.stringify(out.steps[name]));
};

// time from the start of the process to the first answered request (5 starts)
const firsts = [];
for (let i = 0; i < 5; i++) {
  await s.edge.stop();
  const t0 = Date.now();
  await s.startEdge();
  const k = (await s.mint(HOSTS.rec)).key;
  let r, tries = 0;
  do { tries++; r = await raw(s.port, `GET /ok HTTP/1.1${CRLF}Host: ${HOSTS.rec}${CRLF}Cookie: __Host-zae=${k}${CRLF}${CRLF}`, { quiet: 200 }); if (!r.text) await sleep(5); } while (!r.text && tries < 400);
  firsts.push({ firstLineMs: s.startMs, firstAnswerMs: Date.now() - t0, tries, status: r.text.slice(9, 12) });
}
out.firstRequest = firsts;
console.log(kind, 'first request', JSON.stringify(firsts));
const kA = (await s.mint(HOSTS.app)).key, kP = (await s.mint(HOSTS.probe)).key;
await step('at rest, 5 s after start', async () => { await sleep(5000); return {}; });
await step('200 small requests, one after another (probe /whoami)', async () => { for (let i = 0; i < 200; i++) curl(HOSTS.probe, kP, '/whoami'); return {}; });
await step('100 MB carried down (test app /source/100000000)', async () => ({ bytes: curl(HOSTS.app, kA, '/source/100000000').length }));
fs.writeFileSync(`${work}/up50`, Buffer.alloc(50_000_000, 7));
await step('50 MB carried up (test app /sink)', async () => ({ report: curl(HOSTS.app, kA, '/sink', ['-X', 'POST', '--data-binary', `@${work}/up50`]).toString().trim().slice(0, 14) }));
fs.rmSync(`${work}/up50`);
await step('20 parallel streams of 5 MB', async () => { await Promise.all(Array.from({ length: 20 }, () => new Promise((res) => execFile('curl', ['-s', '-o', '/dev/null', '-H', `Host: ${HOSTS.app}`, '-H', `Cookie: __Host-zae=${kA}`, `http://127.0.0.1:${s.port}/source/5000000`], res)))); return {}; });
await step('100 idle WebSockets open for 20 s (probe /ws, a tick a second)', async () => {
  const ws = []; for (let i = 0; i < 100; i++) { const w = new WS(`ws://127.0.0.1:${s.port}/ws`, { headers: { host: HOSTS.probe, cookie: `__Host-zae=${kP}` } }); ws.push(w); w.on('error', () => {}); w.on('message', () => {}); }
  await sleep(20000); const open = ws.filter((w) => w.readyState === 1).length;
  const during = { rssMB: +rss(pid()).toFixed(1), threads: threads(pid()) };
  ws.forEach((w) => w.close()); await sleep(1000); return { open, duringRssMB: during.rssMB };
});
await step('100 MB carried down while 100 WebSockets are open', async () => {
  const ws = []; for (let i = 0; i < 100; i++) { const w = new WS(`ws://127.0.0.1:${s.port}/ws`, { headers: { host: HOSTS.probe, cookie: `__Host-zae=${kP}` } }); ws.push(w); w.on('error', () => {}); w.on('message', () => {}); }
  await sleep(3000); const n = curl(HOSTS.app, kA, '/source/100000000').length; const open = ws.filter((w) => w.readyState === 1).length; ws.forEach((w) => w.close()); return { bytes: n, open };
});
fs.writeFileSync(new URL(`../results/resources-${kind}.json`, import.meta.url), JSON.stringify(out, null, 2));
await s.stop();
