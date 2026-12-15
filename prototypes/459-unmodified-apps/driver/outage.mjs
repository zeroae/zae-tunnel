// PROTOTYPE (#459): question 3. The proxy goes away for 30 s and returns: refused, or answering 503 with Retry-After.
// node outage.mjs <A|B> <refuse|503> [seconds=30]
import fs from 'node:fs';
import net from 'node:net';
import { setup, startA, startB, start503, sleep, launch, url, pairLink, redact, work, scratch, PUBLIC_PORT } from './lib.mjs';
const [kind, how, secs = '30'] = process.argv.slice(2);
const env = await setup({ t3: true });
const make = () => (kind === 'A' ? startA : startB)({}, env.ends);
let edge = make(); await sleep(2000);
const up = () => new Promise(res => { const s = net.connect(PUBLIC_PORT, '127.0.0.1'); s.on('connect', () => { s.destroy(); res(true); }); s.on('error', () => res(false)); });
const browser = await launch(); const ctx = await browser.newContext({ ignoreHTTPSErrors: true, viewport: { width: 1300, height: 800 } });
const ev = []; const T = () => Date.now();
const watch = (page, label) => page.on('websocket', ws => {
  const u = redact(ws.url()).replace(/\?.*/, ''); let first = true; ev.push({ t: T(), label, ev: 'created', u });
  ws.on('framereceived', () => { if (first) { first = false; ev.push({ t: T(), label, ev: 'first-frame', u }); } });
  ws.on('close', () => ev.push({ t: T(), label, ev: 'closed', u })); ws.on('socketerror', e => ev.push({ t: T(), label, ev: 'error', u, e: String(e).slice(0, 80) }));
});
// T3 Code, with a terminal
const t3 = await ctx.newPage(); watch(t3, 't3');
t3.on('request', r => ev.push({ t: T(), label: 't3', ev: 'req', u: r.method() + ' ' + redact(new URL(r.url()).pathname) }));
t3.on('requestfailed', r => ev.push({ t: T(), label: 't3', ev: 'req-failed', u: redact(new URL(r.url()).pathname), e: r.failure()?.errorText }));
t3.on('response', r => { if (r.status() >= 400) ev.push({ t: T(), label: 't3', ev: 'resp-' + r.status(), u: redact(new URL(r.url()).pathname) }); }); await t3.goto(pairLink()); await sleep(4000);
await t3.getByText('Start without an agent').first().click(); await sleep(1500); await t3.getByRole('button', { name: 'Start' }).last().click(); await sleep(3000);
await t3.mouse.click(1241, 26); await sleep(3000);
const marker = (n) => `${scratch}/marker-${n}`;
await t3.keyboard.type(`date +%s > ${marker('before')}\n`); await sleep(1000);
// the probe app: a WebSocket and an EventSource of the page's own, none of which reconnects by itself but EventSource
const probe = await ctx.newPage(); watch(probe, 'probe'); await probe.goto(url('probe'));
await probe.evaluate(() => { window.__log = []; const l = (x) => window.__log.push({ t: Date.now(), x });
  window.__ws = new WebSocket(`wss://${location.host}/ws`); window.__ws.onopen = () => l('ws open'); window.__ws.onclose = (e) => l('ws close ' + e.code); window.__ws.onerror = () => l('ws error');
  const es = new EventSource('/sse'); es.onopen = () => l('sse open'); es.onerror = () => l('sse error readyState=' + es.readyState); es.onmessage = () => { window.__sse = (window.__sse ?? 0) + 1; }; });
// the test app: a page that is only a 404, with a WebSocket of its own
const app = await ctx.newPage(); watch(app, 'testapp'); await app.goto(url('app', '/none'));
await app.evaluate(() => { window.__log = []; const l = (x) => window.__log.push({ t: Date.now(), x }); window.__ws = new WebSocket(`wss://${location.host}/websocket`);
  window.__ws.onopen = () => { l('ws open'); window.__ws.send('x'); }; window.__ws.onclose = (e) => l('ws close ' + e.code); window.__ws.onerror = () => l('ws error'); });
await sleep(6000);
const shots = []; const snap = async (name) => { await t3.screenshot({ path: `${work}/outage-${kind}-${how}-${name}.png` }); shots.push(name); };
const sample = async (label) => ({ at: label, t3Text: redact(await t3.innerText('body')).replace(/\s+/g, ' ').slice(0, 200), t3Banner: (await t3.innerText('body')).split('\n').filter(l => /reconnect|disconnect|offline|lost|connecting|unable|retry/i.test(l)).slice(0, 3).join(' / ') || null });
const t0 = T(); const result = { kind, how, secs: Number(secs), t0, samples: [] };
await edge.stop('SIGKILL'); let b503 = null; if (how === '503') b503 = start503();
ev.push({ t: T(), label: 'harness', ev: 'proxy gone' });
for (const s of [3, 10, 20]) { await sleep(Math.max(0, t0 + s * 1000 - T())); result.samples.push({ ...(await sample(`+${s}s`)), t: T() - t0 }); if (s === 10) await snap('during'); }
await sleep(Math.max(0, t0 + Number(secs) * 1000 - T()));
if (b503) await b503.stop(); edge = make(); const tb = T();
let n = 0; while (!(await up()) && n++ < 100) await sleep(100);
const tr = T(); ev.push({ t: tr, label: 'harness', ev: 'proxy back (port answers)' }); result.backAfterStartMs = tr - tb;
for (const s of [2, 5, 10, 20, 40, 70]) { await sleep(Math.max(0, tr + s * 1000 - T())); result.samples.push({ ...(await sample(`back+${s}s`)), t: T() - t0 }); if (s === 5) await snap('after'); }
await t3.keyboard.type(`date +%s > ${marker('after')}\n`); await sleep(2000);
result.terminal = { before: fs.existsSync(marker('before')), afterReturn: fs.existsSync(marker('after')) };
result.probe = await probe.evaluate(() => ({ log: window.__log, sseMessages: window.__sse })); result.testapp = await app.evaluate(() => window.__log);
for (const p of [result.probe, { log: result.testapp }]) p.log = p.log.map(e => ({ ...e, t: e.t - t0 }));
result.events = ev.map(e => ({ ...e, t: e.t - t0 }));
fs.writeFileSync(`../results/outage-${kind}-${how}.json`, JSON.stringify(result, null, 2));
console.log(JSON.stringify(result.events.filter(e => e.t > -500), null, 0).replace(/\},/g, '},\n'));
console.log(JSON.stringify(result.probe), JSON.stringify(result.testapp), JSON.stringify(result.terminal), result.backAfterStartMs);
console.log(result.samples.map(s => `${s.at} banner=${s.t3Banner} :: ${s.t3Text.slice(0, 90)}`).join('\n'));
await browser.close(); await edge.stop('SIGKILL'); await env.stopAll();
