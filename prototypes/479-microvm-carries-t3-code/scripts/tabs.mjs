// PROTOTYPE #479: N tabs of T3 Code opened together, with a paired browser. A tab that shows no app after
// 20 s, or a refusal, is reloaded, as a person would, at most 6 times. node tabs.mjs <out.json> <N> [<N> ...]
import fs from 'node:fs';
import { launch, context, watch, stats, sleep } from './browser.mjs';
import { open, terminal } from './common.mjs';
const [out, ...ns] = process.argv.slice(2);
const browser = await launch(); const all = [];
for (const n of ns.map(Number)) {
  const ctx = await context(browser, { storageState: 'work/state.json' });
  await sleep(60000);
  const before = await stats();
  const pages = []; const watches = [];
  for (let i = 0; i < n; i++) { const p = await ctx.newPage(); pages.push(p); watches.push(watch(p)); }
  const opened = await Promise.all(pages.map(open));
  await sleep(30000);
  const during = await stats();
  const sum = (o) => watches.reduce((a, w) => { for (const [k, v] of Object.entries(w[o])) a[k] = (a[k] || 0) + v; return a; }, {});
  const socks = watches.flatMap((w) => w.sockets);
  const term = [];
  for (let i = 0; i < Math.min(n, 2); i++) term.push({ tab: i ? n - 1 : 0, ...(await terminal(pages[i ? n - 1 : 0], `n${n}t${i}x${Date.now() % 100000}`)) });
  await pages[0].screenshot({ path: `work/tabs-${n}.png` }).catch(() => {});
  const rec = { n, shown: opened.filter((o) => o.shownMs !== null).length, opened, requests: watches.reduce((a, w) => a + w.requests, 0), statuses: sum('statuses'), failed: sum('failed'),
    sockets: { made: socks.length, open: socks.filter((s) => !s.closed && s.framesIn > 0).length, errors: socks.filter((s) => s.error).length },
    socketsOpenPerTab: watches.map((w) => w.sockets.filter((s) => !s.closed && s.framesIn > 0).length), terminal: term,
    edge: { before, during, cpuShare: +((during.cpuBusy - before.cpuBusy) / Math.max(1, during.cpuAll - before.cpuAll)).toFixed(3) } };
  all.push(rec); console.log(JSON.stringify({ n, shown: rec.shown, reloads: opened.map((o) => o.reloads), shownMs: opened.map((o) => o.shownMs), req: rec.requests, statuses: rec.statuses, sockets: rec.sockets, perTab: rec.socketsOpenPerTab, term, conns: during.conns, peak: during.peakConns, upgraded: during.upgraded, memAvail: during.memAvailMB, rssKB: during.edgeRssKB, cpu: rec.edge.cpuShare }));
  fs.writeFileSync(out, JSON.stringify(all, null, 1));
  await ctx.close();
}
await browser.close();
