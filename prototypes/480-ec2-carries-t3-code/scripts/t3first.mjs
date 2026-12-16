// PROTOTYPE #480: T3 Code in one tab: pair, the first load with an empty cache, a reload, a terminal.
// node t3first.mjs <out.json>   (screenshots and the sign-in state go to ../work/)
import fs from 'node:fs';
import { W } from './lib.mjs';
import { launch, context, url, watch, brief, stats, docker, pairLink, sleep, redact, sampler } from './browser.mjs';
const out = {}; const shot = (p, n) => p.screenshot({ path: W + `shot-${n}.png` });
const browser = await launch();
const ctx = await context(browser);
const page = await ctx.newPage();
const w = watch(page);
const text = () => page.innerText('body').catch(() => '');
/** Waits until the page shows `re`; then until no request has been made for 3 s. */
async function ready(re, limit = 90000) {
  const t = Date.now(); let seen = null;
  while (Date.now() - t < limit) { if (re.test(await text())) { seen = Date.now() - t; break; } await sleep(200); }
  while (Date.now() - w.last < 3000 && Date.now() - t < limit) await sleep(200);
  return { shownMs: seen, quietMs: w.last - t };
}
const s0 = await stats(); const stop = sampler();
let t = Date.now();
const nav = await page.goto(pairLink(), { waitUntil: 'load', timeout: 90000 }).then((r) => r.status()).catch((e) => e.message.split('\n')[0]);
out.firstLoad = { nav, loadMs: Date.now() - t, ...(await ready(/Set up your agents|Start without|Welcome/i)), ...brief(w), url: redact(page.url()).replace(/\?.*/, '') };
await shot(page, 'first');
out.firstLoad.screen = (await text()).replace(/\s+/g, ' ').slice(0, 200);
out.firstLoad.edge = { before: s0, after: await stats() };
console.log(JSON.stringify(out.firstLoad));
fs.writeFileSync(process.argv[2], JSON.stringify(out, null, 1));
if (!out.firstLoad.shownMs && !/Set up|Start/.test(out.firstLoad.screen)) {
  for (let i = 0; i < 3; i++) { Object.assign(w, watch(page)); await page.reload({ timeout: 90000 }).catch(() => {}); const r = await ready(/Set up your agents|Start without|Welcome|Pair/i, 45000); console.log('retry reload', i, JSON.stringify({ ...r, ...brief(w) })); out['retry' + i] = { ...r, ...brief(w) }; await shot(page, 'retry' + i); if (r.shownMs !== null) break; }
}
await ctx.storageState({ path: W + 'state.json' });
// reload, with the browser's cache
await sleep(20000);
Object.keys(w.statuses).forEach((k) => delete w.statuses[k]); w.requests = 0; w.failed = {}; w.bad.length = 0; w.sockets.length = 0; w.last = Date.now();
t = Date.now();
await page.reload({ waitUntil: 'load', timeout: 90000 }).catch(() => {});
out.reload = { loadMs: Date.now() - t, ...(await ready(/Set up your agents|Start without|Welcome|terminal/i)), ...brief(w) };
await shot(page, 'reload'); out.reload.screen = (await text()).replace(/\s+/g, ' ').slice(0, 200);
console.log(JSON.stringify(out.reload));
// the terminal, as #473 opened it
try {
  await page.getByText('Start without an agent').first().click({ timeout: 15000 }); await sleep(2000);
  await page.getByRole('button', { name: 'Start' }).last().click({ timeout: 15000 }); await sleep(4000);
  await shot(page, 'project');
  await page.mouse.click(1241, 26); await sleep(4000);
  await shot(page, 'terminal');
  docker('rm -f $HOME/marker');
  const k = Date.now();
  await page.keyboard.type('echo through-the-edge > $HOME/marker\n', { delay: 20 });
  let got = false; for (let i = 0; i < 50 && !got; i++) { got = docker('cat $HOME/marker 2>/dev/null || true').trim() === 'through-the-edge'; if (!got) await sleep(200); }
  out.terminal = { markerWritten: got, ms: Date.now() - k };
  await shot(page, 'typed');
} catch (e) { out.terminal = { error: e.message.split('\n')[0] }; await shot(page, 'terminal-error'); }
await ctx.storageState({ path: W + 'state.json' });
out.afterwards = { url: page.url().replace(/^https:\/\/[^/]+/, '').replace(/\?.*/, ''), edge: await stats(), ...brief(w) };
fs.writeFileSync(W + 'tab-url', page.url());
fs.writeFileSync(process.argv[2], JSON.stringify(out, null, 1));
console.log(JSON.stringify(out.terminal), JSON.stringify(out.afterwards.sockets));
out.machine = await stop(); console.log(JSON.stringify(out.machine)); fs.writeFileSync(process.argv[2], JSON.stringify(out, null, 1));
await browser.close();
