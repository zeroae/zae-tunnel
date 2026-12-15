// PROTOTYPE (#459): question 5. Memory and processor use of each proxy at rest and while it relays. Short bursts only.
// node resources.mjs <A|B>
import fs from 'node:fs';
import { execFileSync } from 'node:child_process';
import { setup, startA, startB, sleep, launch, url, pairLink, work, HOSTS, PUBLIC_PORT } from './lib.mjs';
const [kind] = process.argv.slice(2);
const env = await setup({ t3: true });
const edge = (kind === 'A' ? startA : startB)({}, env.ends); await sleep(2500);
const pids = Object.fromEntries(Object.entries(edge.procs).map(([k, p]) => [k, p.pid]));
const stat = (pid) => { const f = fs.readFileSync(`/proc/${pid}/stat`, 'utf8').split(') ')[1].split(' '); return (Number(f[11]) + Number(f[12])) / 100; };
const status = (pid, k) => Number(new RegExp(`${k}:\\s+(\\d+)`).exec(fs.readFileSync(`/proc/${pid}/status`, 'utf8'))[1]);
const snap = () => ({ wall: Date.now() / 1000, ...Object.fromEntries(Object.entries(pids).map(([k, pid]) => [k, { cpu: stat(pid), rss: status(pid, 'VmRSS'), hwm: status(pid, 'VmHWM'), threads: status(pid, 'Threads') }])) });
const delta = (a, b) => { const r = { wallS: +(b.wall - a.wall).toFixed(2) }; for (const k of Object.keys(pids)) r[k] = { cpuS: +(b[k].cpu - a[k].cpu).toFixed(2), cpuPct: +(100 * (b[k].cpu - a[k].cpu) / (b.wall - a.wall)).toFixed(1), rssKB: b[k].rss, peakRssKB: b[k].hwm, threads: b[k].threads }; return r; };
const curl = (host, path, extra = []) => execFileSync('curl', ['-sk', '--max-time', '120', '--resolve', `${HOSTS[host]}:${PUBLIC_PORT}:127.0.0.1`, ...extra, `https://${HOSTS[host]}:${PUBLIC_PORT}${path}`], { encoding: 'buffer', maxBuffer: 1 << 30 });
const out = { kind, pids: Object.keys(pids), steps: {} };
const step = async (name, fn) => { const a = snap(); const info = await fn(); const b = snap(); out.steps[name] = { ...delta(a, b), ...info }; console.log(name, JSON.stringify(out.steps[name])); };

await step('start (after 2.5 s)', async () => ({}));
await step('rest 30 s, nothing open', async () => { await sleep(30000); return {}; });
await step('one small page x200 sequential (probe /whoami)', async () => { for (let i = 0; i < 200; i++) curl('probe', '/whoami'); return { requests: 200 }; });
await step('download 100 MB (test app /source)', async () => { const t = Date.now(); const n = curl('app', '/source/100000000').length; return { bytes: n, mbPerS: +(n / 1e6 / ((Date.now() - t) / 1000)).toFixed(1) }; });
fs.writeFileSync(`${work}/up50`, Buffer.alloc(50_000_000, 7));
await step('upload 50 MB (test app /sink)', async () => { const t = Date.now(); const r = curl('app', '/sink', ['-X', 'POST', '--data-binary', `@${work}/up50`]).toString().trim().slice(0, 12); return { report: r, mbPerS: +(50 / ((Date.now() - t) / 1000)).toFixed(1) }; });
fs.rmSync(`${work}/up50`);
await step('20 parallel streams of 5 MB', async () => { const t = Date.now(); await Promise.all(Array.from({ length: 20 }, () => new Promise((res) => { import('node:child_process').then(({ execFile }) => execFile('curl', ['-sk', '--max-time', '120', '--resolve', `${HOSTS.app}:${PUBLIC_PORT}:127.0.0.1`, '-o', '/dev/null', `https://${HOSTS.app}:${PUBLIC_PORT}/source/5000000`], res)); }))); return { streams: 20, totalMB: 100, wallS2: +((Date.now() - t) / 1000).toFixed(1) }; });
const { default: WS } = await import('ws');
await step('WebSocket echo: 300 x 64 KB (probe /ws)', async () => { const w = new WS(`wss://127.0.0.1:${PUBLIC_PORT}/ws`, { headers: { host: HOSTS.probe }, rejectUnauthorized: false }); await new Promise(r => w.on('open', r)); let got = 0; const done = new Promise(r => w.on('message', (d, bin) => { if (bin && ++got === 300) r(); })); const b = Buffer.alloc(65536, 1); for (let i = 0; i < 300; i++) w.send(b); await done; w.close(); return { messages: 300, mb: 19.7 }; });
await step('100 idle WebSockets open for 20 s (probe /ws, a tick a second)', async () => { const ws = []; for (let i = 0; i < 100; i++) { const w = new WS(`wss://127.0.0.1:${PUBLIC_PORT}/ws`, { headers: { host: HOSTS.probe }, rejectUnauthorized: false }); ws.push(w); w.on('error', () => {}); } await sleep(20000); const open = ws.filter(w => w.readyState === 1).length; ws.forEach(w => w.close()); await sleep(1000); return { open }; });
// T3 Code in Chromium: pair, load, move between screens
const browser = await launch(); const ctx = await browser.newContext({ ignoreHTTPSErrors: true, viewport: { width: 1300, height: 800 } }); const page = await ctx.newPage();
await step('T3 Code in Chromium: pair, start page, terminal, 20 s of it open', async () => {
  await page.goto(pairLink()); await sleep(4000); await page.getByText('Start without an agent').first().click(); await sleep(1500); await page.getByRole('button', { name: 'Start' }).last().click(); await sleep(3000);
  await page.mouse.click(1241, 26); await sleep(3000); await page.keyboard.type('ls -R / 2>/dev/null | head -20000 > /dev/null; echo done\n'); await sleep(15000); return {};
});
await step('rest 30 s again, T3 tab open and untouched', async () => { await sleep(30000); return {}; });
fs.writeFileSync(`../results/resources-${kind}.json`, JSON.stringify(out, null, 2));
await browser.close(); await edge.stop(); await env.stopAll();
