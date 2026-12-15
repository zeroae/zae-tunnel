// PROTOTYPE (#459): questions 1 and 2 for T3 Code, in Chromium, through A or B. node t3matrix.mjs <A|B> <pass|rewrite|hostonly>
import fs from 'node:fs';
import { setup, startA, startB, sleep, launch, url, pairLink, redact, work } from './lib.mjs';
const [kind, mode] = process.argv.slice(2);
const env = await setup({ t3: true });
const edge = (kind === 'A' ? startA : startB)({ rewrite: mode === 'rewrite', hostonly: mode === 'hostonly' }, env.ends);
await sleep(2000);
const browser = await launch();
const ctx = await browser.newContext({ ignoreHTTPSErrors: true });
const page = await ctx.newPage();
const out = { kind, mode, sockets: [], problems: [] };
page.on('websocket', ws => { const w = { fullUrl: ws.url(), url: redact(ws.url()).replace(/\?.*/, ''), opened: Date.now(), closed: null, framesIn: 0, framesOut: 0, bytesIn: 0, bytesOut: 0 };
  out.sockets.push(w); ws.on('close', () => w.closed = Date.now());
  ws.on('framereceived', f => { w.framesIn++; w.bytesIn += f.payload.length; }); ws.on('framesent', f => { w.framesOut++; w.bytesOut += f.payload.length; }); ws.on('socketerror', e => out.problems.push('socketerror ' + e)); });
page.on('response', r => { if (r.status() >= 400) out.problems.push(`http ${r.status()} ${redact(r.url())}`); });
page.on('requestfailed', r => out.problems.push('failed ' + redact(r.url()) + ' ' + r.failure()?.errorText));
page.on('console', m => { if (m.type() === 'error') out.problems.push('console error: ' + redact(m.text()).slice(0, 160)); });
const link = pairLink();
await page.goto(link, { waitUntil: 'load' }); await sleep(5000);
out.afterPair = { url: redact(page.url()), title: await page.title(), welcome: /Set up your agents|Welcome/i.test(await page.innerText('body')) };
out.cookies = (await ctx.cookies()).map(c => ({ name: c.name.replace(/_[0-9a-f]{6,}$/, '_<id>'), httpOnly: c.httpOnly, secure: c.secure, sameSite: c.sameSite, days: Math.round((c.expires - Date.now() / 1000) / 86400) }));
await page.reload(); await sleep(4000);
out.afterReload = { url: redact(page.url()), signedIn: !/pair|sign|login/i.test(page.url()) && /Set up your agents/i.test(await page.innerText('body')) };
await page.screenshot({ path: `${work}/t3-${kind}-${mode}.png` });
// the app's own WebSocket address, opened again five times once everything has settled
const addr = out.sockets.map(x => x.fullUrl).find(Boolean);
out.freshSockets = await page.evaluate(async (u) => { const r = []; for (let i = 0; i < 5; i++) r.push(await new Promise(res => { const w = new WebSocket(u); const t = setTimeout(() => res('timeout'), 5000); w.onopen = () => { clearTimeout(t); res('open'); w.close(); }; w.onerror = () => { clearTimeout(t); res('failed'); }; })); return r; }, addr);
// a WebSocket from a program that sets its own Origin, with the signed-in cookie, as a hostile page's browser would
import('ws').then(() => {});
const { default: WS } = await import('ws');
const cookie = (await ctx.cookies()).map(c => `${c.name}=${c.value}`).join('; ');
const tryOrigin = (origin, withCookie = true) => new Promise(res => {
  const h = { host: `desk.tunnels.test:8443` }; if (origin) h.origin = origin; if (withCookie) h.cookie = cookie;
  const w = new WS(`wss://127.0.0.1:8443/ws${new URL(addr).search}`, { headers: h, rejectUnauthorized: false });
  const t = setTimeout(() => { res('timeout'); w.terminate(); }, 5000);
  w.on('open', () => { clearTimeout(t); res('open'); w.close(); }); w.on('unexpected-response', (_q, r) => { clearTimeout(t); res('HTTP ' + r.statusCode); }); w.on('error', () => {});
});
out.originProbe = { public: await tryOrigin('https://desk.tunnels.test:8443'), foreign: await tryOrigin('https://evil.example'), none: await tryOrigin(null), publicOriginNoCookie: await tryOrigin('https://desk.tunnels.test:8443', false) };
// a second tab in the same context, as a person opens another
const tab2 = await ctx.newPage(); await tab2.goto(url('desk', '/')); await sleep(3000);
out.secondTab = { url: redact(tab2.url()), signedIn: /Set up your agents/i.test(await tab2.innerText('body')) };
out.openSockets = out.sockets.filter(s => !s.closed).length;
out.sockets = out.sockets.map(s => ({ url: s.url, open: !s.closed, framesIn: s.framesIn, framesOut: s.framesOut, bytesIn: s.bytesIn, bytesOut: s.bytesOut }));
fs.writeFileSync(`../results/t3-${kind}-${mode}.json`, JSON.stringify(out, null, 2));
console.log(JSON.stringify(out, null, 1));
await browser.close(); await edge.stop(); await env.stopAll();
