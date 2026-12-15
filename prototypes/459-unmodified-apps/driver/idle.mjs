// PROTOTYPE (#459): question 4. What a T3 Code tab that nobody touches says over its WebSocket, in front and hidden.
// node idle.mjs <A|B> <minutes per phase>. "Hidden" is emulated: document.visibilityState and `hidden` read "hidden" and a
// visibilitychange event fires (this machine has no window manager, so Chromium cannot hide a tab itself).
import fs from 'node:fs';
import { setup, startA, startB, sleep, launch, url, pairLink, redact, work, scratch } from './lib.mjs';
const [kind = 'B', minutes = '16'] = process.argv.slice(2);
const env = await setup({ t3: true, tap: true });
const edge = (kind === 'A' ? startA : startB)({}, env.ends); await sleep(2000);
const browser = await launch(); const ctx = await browser.newContext({ ignoreHTTPSErrors: true, viewport: { width: 1300, height: 800 } });
const page = await ctx.newPage();
const reqs = []; const sockets = [];
page.on('request', r => { if (!/^wss?:/.test(r.url())) reqs.push({ t: Date.now(), m: r.method(), u: redact(new URL(r.url()).pathname) }); });
page.on('websocket', ws => { const w = { t: Date.now(), closed: null }; sockets.push(w); ws.on('close', () => w.closed = Date.now()); });
await page.goto(pairLink()); await sleep(4000);
await page.getByText('Start without an agent').first().click(); await sleep(1500); await page.getByRole('button', { name: 'Start' }).last().click(); await sleep(3000);
await page.goto(url('desk', '/')); await sleep(5000); // settle on the app's own start page; nothing is touched from here on
const cpu = (pid) => { const f = fs.readFileSync(`/proc/${pid}/stat`, 'utf8').split(') ')[1].split(' '); return (Number(f[11]) + Number(f[12])) / 100; };
const rss = (pid) => Number(/VmRSS:\s+(\d+)/.exec(fs.readFileSync(`/proc/${pid}/status`, 'utf8'))[1]);
const edgePids = Object.fromEntries(Object.entries(edge.procs).map(([k, p]) => [k, p.pid]));
const phases = []; const samples = [];
const setHidden = (h) => page.evaluate((h) => {
  if (!window.__vis) { window.__vis = true; Object.defineProperty(document, 'visibilityState', { get: () => window.__h ? 'hidden' : 'visible', configurable: true }); Object.defineProperty(document, 'hidden', { get: () => !!window.__h, configurable: true }); }
  window.__h = h; document.dispatchEvent(new Event('visibilitychange')); window.dispatchEvent(new Event(h ? 'blur' : 'focus'));
}, h);
for (const [name, hidden] of [['front', false], ['hidden', true]]) {
  await setHidden(hidden); const start = Date.now(); phases.push({ name, start, end: start + Number(minutes) * 60000 });
  while (Date.now() < start + Number(minutes) * 60000) {
    await sleep(30000);
    samples.push({ t: Date.now(), phase: name, ...Object.fromEntries(Object.entries(edgePids).flatMap(([k, pid]) => [[k + '_rssKB', rss(pid)], [k + '_cpuS', cpu(pid)]])) });
  }
}
await sleep(1000);
const lines = fs.readFileSync(`${work}/tap.jsonl`, 'utf8').trim().split('\n').map(l => JSON.parse(l));
const summary = { kind, minutesPerPhase: Number(minutes), note: 'hidden is emulated (visibilityState and visibilitychange), not Chromium\'s own', phases: [] };
for (const ph of phases) {
  const inPh = (x) => x.t >= ph.start && x.t < ph.end;
  const fr = lines.filter(l => l.op !== undefined && inPh(l)); const rq = lines.filter(l => l.req && inPh(l));
  const by = (d, f) => fr.filter(l => l.d === d && f(l));
  const op = (n) => ({ 1: 'text', 2: 'binary', 8: 'close', 9: 'ping', 10: 'pong' }[n] ?? 'op' + n);
  const counts = {}; for (const l of fr) { const k = `${l.d === 'c2s' ? 'browser→app' : 'app→browser'} ${op(l.op)}`; counts[k] ??= { frames: 0, wireBytes: 0 }; counts[k].frames++; counts[k].wireBytes += l.wire; }
  const ts = fr.map(l => l.t).sort((a, b) => a - b); let gap = 0, from = ph.start; for (const t of [...ts, ph.end]) { gap = Math.max(gap, t - from); from = t; }
  const httpr = reqs.filter(r => r.t >= ph.start && r.t < ph.end); const rt = httpr.map(r => r.t).sort((a, b) => a - b); let hgap = 0; from = ph.start; for (const t of [...rt, ph.end]) { hgap = Math.max(hgap, t - from); from = t; }
  const all = [...ts, ...rt].sort((a, b) => a - b); let agap = 0; from = ph.start; for (const t of [...all, ph.end]) { agap = Math.max(agap, t - from); from = t; }
  const pathCounts = {}; for (const r of httpr) pathCounts[r.m + ' ' + r.u] = (pathCounts[r.m + ' ' + r.u] ?? 0) + 1;
  summary.phases.push({ name: ph.name, seconds: (ph.end - ph.start) / 1000, wsFrames: fr.length, wsWireBytesTotal: fr.reduce((a, l) => a + l.wire, 0), byKind: counts, longestWsSilenceS: gap / 1000, httpRequests: httpr.length, httpByPath: pathCounts, longestHttpSilenceS: hgap / 1000, longestSilenceAnyS: agap / 1000, wsOpened: sockets.filter(s => s.t >= ph.start && s.t < ph.end).length, wsClosedDuring: sockets.filter(s => s.closed && s.closed >= ph.start && s.closed < ph.end).length });
}
summary.edge = { pids: Object.keys(edgePids), samples: samples.map(s => ({ ...s, t: Math.round((s.t - phases[0].start) / 1000) })) };
fs.writeFileSync(`../results/idle-${kind}.json`, JSON.stringify(summary, null, 2));
fs.writeFileSync(`../results/idle-${kind}-frames.json`, JSON.stringify(lines.filter(l => l.op !== undefined).map(l => [Math.round((l.t - phases[0].start) / 100) / 10, l.id, l.d === 'c2s' ? 'c' : 's', l.op, l.wire])));
console.log(JSON.stringify(summary.phases, null, 1));
await browser.close(); await edge.stop(); await env.stopAll();
