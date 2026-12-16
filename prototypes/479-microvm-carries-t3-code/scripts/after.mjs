// PROTOTYPE #479: after one load of T3 Code, is a plain request refused, and for how long?
// node after.mjs <out.json> [keep|close]
import fs from 'node:fs';
import { launch, context, url, watch, brief, sleep, SECRET } from './browser.mjs';
const [out, keep = 'close'] = process.argv.slice(2);
const browser = await launch(); const ctx = await context(browser, { storageState: 'work/state.json' });
await sleep(60000);
const page = await ctx.newPage(); const w = watch(page);
const t0 = Date.now();
await page.goto(url('t3'), { waitUntil: 'load', timeout: 60000 }).catch(() => {});
await sleep(8000);
const r = { keep, load: brief(w), probes: [] };
if (keep === 'close') await page.close();
for (let i = 0; i < 30; i++) {
  const x = await fetch(url('probe', '/'), { headers: { 'x-proto-secret': SECRET } });
  const body = await x.text();
  r.probes.push({ at: Math.round((Date.now() - t0) / 1000), status: x.status, how: x.headers.get('x-proto-how'), body: x.status === 200 ? undefined : body.slice(0, 40) });
  await sleep(2000);
}
r.requestsWhileWaiting = keep === 'keep' ? w.requests - r.load.requests : 0;
fs.writeFileSync(out, JSON.stringify(r, null, 1));
console.log(JSON.stringify(r.load), r.probes.map((p) => `${p.at}:${p.status}`).join(' '), r.requestsWhileWaiting);
await browser.close();
