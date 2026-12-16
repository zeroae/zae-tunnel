// PROTOTYPE #479: T3 Code's first load with an empty cache, several times, each after a minute's quiet so
// that the request budget is full. node t3load.mjs <out.json> <n> [suspend <microvm-id>]
import fs from 'node:fs';
import { execFileSync } from 'node:child_process';
import { launch, context, url, watch, brief, pairLink, sleep, redact } from './browser.mjs';
const [out, n = '3', mode, id] = process.argv.slice(2);
const browser = await launch(); const runs = [];
for (let i = 0; i < Number(n); i++) {
  const ctx = await context(browser);
  const page = await ctx.newPage(); const w = watch(page);
  const text = () => page.innerText('body').catch(() => '');
  const link = pairLink();
  await sleep(60000);
  if (mode === 'suspend') { execFileSync('aws', ['lambda-microvms', 'suspend-microvm', '--microvm-identifier', id]); await sleep(30000); }
  const r = { navigations: [] }; const t0 = Date.now();
  const ui = /What should we work on|Set up your agents/i; // the shell of the app is up
  let target = link;
  for (let k = 0; k < 8 && !r.shownMs; k++) {
    const nav = await (k && page.url() === target ? page.reload({ waitUntil: 'load', timeout: 60000 }) : page.goto(target, { waitUntil: 'load', timeout: 60000 })).then((x) => x?.status()).catch((e) => e.message.split('\n')[0].slice(0, 80));
    r.navigations.push({ status: nav, at: Date.now() - t0 });
    for (let j = 0; j < 150; j++) {
      if (ui.test(await text())) { r.shownMs = Date.now() - t0; break; }
      if (nav >= 400 || (Date.now() - w.last > 8000)) break; // refused, or stuck: a person would reload
      await sleep(200);
    }
    if (!r.shownMs) { r.screenWhenStuck ??= (await text()).replace(/\s+/g, ' ').slice(0, 120); await page.screenshot({ path: `work/stuck-${i}-${k}.png` }); await sleep(3000); target = /pair/.test(page.url()) ? page.url() : url('t3'); }
  }
  while (Date.now() - w.last < 4000 && Date.now() - t0 < 120000) await sleep(200);
  Object.assign(r, { quietMs: w.last - t0, ...brief(w) });
  // a reload, with the browser's cache, a minute later
  await sleep(45000); w.reset(); const t1 = Date.now();
  const nav = await page.reload({ waitUntil: 'load', timeout: 60000 }).then((x) => x?.status()).catch(() => 'error');
  for (let j = 0; j < 100 && !ui.test(await text()); j++) await sleep(200);
  const shown = ui.test(await text()) ? Date.now() - t1 : null;
  while (Date.now() - w.last < 4000 && Date.now() - t1 < 60000) await sleep(200);
  r.reload = { nav, shownMs: shown, quietMs: w.last - t1, ...brief(w) };
  runs.push(r); console.log(JSON.stringify({ i, navs: r.navigations.map((x) => x.status), shownMs: r.shownMs, quietMs: r.quietMs, req: r.requests, again: r.askedAgain, statuses: r.statuses, failed: r.failed, reload: [r.reload.nav, r.reload.shownMs, r.reload.requests, r.reload.statuses] }));
  fs.writeFileSync(out, JSON.stringify(runs, null, 1));
  await ctx.close();
}
await browser.close();
