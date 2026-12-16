// PROTOTYPE #480 (479's): N tabs of T3 Code opened together, with a paired browser. A tab that shows no app
// after 20 s, or a refusal, is reloaded, as a person would, at most 6 times. node tabs.mjs <out.json> <N> ...
import fs from 'node:fs';
import { W } from './lib.mjs';
import { launch, context, watch, sampler, sleep } from './browser.mjs';
import { open, terminal } from './common.mjs';
const [out, ...ns] = process.argv.slice(2);
const browser = await launch(); const all = [];
for (const n of ns.map(Number)) {
  const ctx = await context(browser, undefined, { storageState: W + 'state.json' });
  await sleep(5000);
  const stop = sampler();
  const pages = []; const watches = [];
  for (let i = 0; i < n; i++) { const p = await ctx.newPage(); pages.push(p); watches.push(watch(p)); }
  const opened = await Promise.all(pages.map(open));
  await sleep(10000);
  const sum = (o) => watches.reduce((a, w) => { for (const [k, v] of Object.entries(w[o])) a[k] = (a[k] || 0) + v; return a; }, {});
  const socks = watches.flatMap((w) => w.sockets);
  const term = [];
  for (const i of [...new Set([0, n - 1])]) term.push({ tab: i, ...(await terminal(pages[i], `n${n}t${i}x${Date.now() % 100000}`)) });
  const rec = { n, shown: opened.filter((o) => o.shownMs !== null).length, opened, requests: watches.reduce((a, w) => a + w.requests, 0), statuses: sum('statuses'), failed: sum('failed'),
    sockets: { made: socks.length, open: socks.filter((s) => !s.closed && s.framesIn > 0).length, errors: socks.filter((s) => s.error).length }, terminal: term, machine: await stop() };
  all.push(rec); console.log(JSON.stringify({ n, shown: rec.shown, reloads: opened.map((o) => o.reloads), shownMs: opened.map((o) => o.shownMs), req: rec.requests, statuses: rec.statuses, failed: rec.failed, sockets: rec.sockets, term, machine: rec.machine }));
  fs.writeFileSync(out, JSON.stringify(all, null, 1));
  await ctx.close();
}
await browser.close();
