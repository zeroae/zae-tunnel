// PROTOTYPE (#473): T3 Code, unmodified, in Chromium through the hyper or the Pingora edge, signed in at the fake sign-in host first.
// node t3.mjs <hyper|pingora>
import fs from 'node:fs';
import { stack, sleep, PORTS, HOSTS } from './lib.mjs';
import { tlsTerm, launch, url, visit, startT3, pairLink, redact, scratch } from './browser.mjs';
const [kind] = process.argv.slice(2);
const dir = scratch();
const t3 = await startT3(dir);
const s = await stack(kind, { t3: true });
const term = await tlsTerm(s.port);
const browser = await launch();
const ctx = await browser.newContext({ ignoreHTTPSErrors: true, viewport: { width: 1300, height: 800 } });
const page = await ctx.newPage();
const out = { kind, sockets: [], problems: [] };
page.on('websocket', (ws) => { const w = { url: redact(ws.url()).replace(/\?.*/, ''), full: ws.url(), opened: Date.now(), closed: null, framesIn: 0 }; out.sockets.push(w); ws.on('close', () => (w.closed = Date.now())); ws.on('framereceived', () => w.framesIn++); ws.on('socketerror', (e) => out.problems.push('socketerror ' + e)); });
page.on('response', (r) => { if (r.status() >= 400) out.problems.push(`http ${r.status()} ${redact(r.url())}`); });
page.on('requestfailed', (r) => out.problems.push('failed ' + redact(r.url()) + ' ' + r.failure()?.errorText));
// the edge's sign-in first: the visitor's cookie. T3 Code's own pairing comes after, as the 459 prototype had it.
await visit(page, 'desk', '/');
out.afterEdgeSignIn = { url: redact(page.url()), title: await page.title() };
await page.goto(pairLink(t3.home), { waitUntil: 'load' }); await sleep(5000);
out.afterPair = { url: redact(page.url()), welcome: /Set up your agents|Welcome/i.test(await page.innerText('body')) };
out.cookies = (await ctx.cookies()).map((c) => ({ name: c.name.replace(/_[0-9a-f]{6,}$/, '_<id>'), host: c.domain, httpOnly: c.httpOnly, secure: c.secure, sameSite: c.sameSite }));
await page.reload(); await sleep(4000);
out.afterReload = { url: redact(page.url()), signedIn: !/pair|sign|login/i.test(page.url()) && /Set up your agents/i.test(await page.innerText('body')) };
const addr = out.sockets.map((x) => x.full).find(Boolean);
out.freshSockets = await page.evaluate(async (u) => { const r = []; for (let i = 0; i < 5; i++) r.push(await new Promise((res) => { const w = new WebSocket(u); const t = setTimeout(() => res('timeout'), 5000); w.onopen = () => { clearTimeout(t); res('open'); w.close(); }; w.onerror = () => { clearTimeout(t); res('failed'); }; })); return r; }, addr);
// the terminal
await page.getByText('Start without an agent').first().click(); await sleep(1500);
await page.getByRole('button', { name: 'Start' }).last().click(); await sleep(3000);
await page.mouse.click(1241, 26); await sleep(3000);
const marker = `${dir}/marker-473`;
await page.keyboard.type(`echo through-the-edge > ${marker}\n`); await sleep(2000);
out.terminal = { markerWritten: fs.existsSync(marker) && fs.readFileSync(marker, 'utf8').trim() === 'through-the-edge' };
// a second tab: the visitor's cookie is the edge's, T3's own is T3's
const tab2 = await ctx.newPage(); await tab2.goto(url('desk', '/')); await sleep(3000);
out.secondTab = { url: redact(tab2.url()), signedIn: /Set up your agents|Start|terminal/i.test(await tab2.innerText('body')) && new URL(tab2.url()).hostname === HOSTS.desk };
// the cross-site check, with T3's own socket address: a program with the cookie and a foreign Origin
const { default: WS } = await import('ws');
const cookie = (await ctx.cookies()).map((c) => `${c.name}=${c.value}`).join('; ');
const tryOrigin = (origin) => new Promise((res) => {
  const h = { host: `${HOSTS.desk}:${PORTS.tls}`, cookie }; if (origin) h.origin = origin;
  const w = new WS(`wss://127.0.0.1:${PORTS.tls}/ws${new URL(addr).search}`, { headers: h, rejectUnauthorized: false });
  const t = setTimeout(() => { res('timeout'); w.terminate(); }, 5000);
  w.on('open', () => { clearTimeout(t); res('open'); w.close(); }); w.on('unexpected-response', (_q, r) => { clearTimeout(t); res('HTTP ' + r.statusCode); }); w.on('error', () => {});
});
out.originProbe = { public: await tryOrigin(`https://${HOSTS.desk}:${PORTS.tls}`), foreign: await tryOrigin('https://evil.example'), none: await tryOrigin(null) };
out.openSockets = out.sockets.filter((x) => !x.closed).length;
out.sockets = out.sockets.map(({ full, ...x }) => ({ ...x, open: !x.closed }));
fs.writeFileSync(new URL(`../results/t3-${kind}.json`, import.meta.url), JSON.stringify(out, null, 2));
console.log(JSON.stringify(out, null, 1));
await browser.close(); term.close(); await s.stop(); t3.kill('SIGTERM'); fs.rmSync(dir, { recursive: true, force: true });
