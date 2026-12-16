// PROTOTYPE #480: ten people: ten browser contexts with empty caches, each with a pairing link of its own
// (made beforehand), open T3 Code within about 2 s. node ten.mjs <out.json> <runs>
import fs from 'node:fs';
import { W } from './lib.mjs';
import { launch, context, watch, sampler, sleep, pairLink } from './browser.mjs';
const at = (i) => ({ c: 'zae-proto480-device' + (i % 4 ? '-' + (i % 4 + 1) : ''), host: 't3' + (i % 4 ? '-' + (i % 4 + 1) : '') });
import { ui, text, terminal } from './common.mjs';
const [out, runs = '3'] = process.argv.slice(2);
const browser = await launch(); const all = [];
for (let run = 1; run <= Number(runs); run++) {
  const people = [];
  for (let i = 0; i < 10; i++) { const ctx = await context(browser); const page = await ctx.newPage(); people.push({ ctx, page, w: watch(page), link: pairLink(at(i).c, at(i).host) }); }
  await sleep(10000);
  const stop = sampler(); const t = Date.now();
  const opened = await Promise.all(people.map(async (p, i) => {
    await sleep(i * 200);
    const t0 = Date.now(); let reloads = 0; const navs = [];
    for (;;) {
      const s = await (reloads ? p.page.reload({ waitUntil: 'load', timeout: 45000 }) : p.page.goto(p.link, { waitUntil: 'load', timeout: 45000 })).then((r) => r?.status()).catch(() => 'error');
      navs.push(s);
      for (let j = 0; j < (s >= 400 ? 0 : 150); j++) { if (ui.test(await text(p.page))) return { shownMs: Date.now() - t0, reloads, navs }; await sleep(200); }
      if (reloads++ >= 4) return { shownMs: null, reloads: 4, navs, screen: (await text(p.page)).replace(/\s+/g, ' ').slice(0, 100) };
      await sleep(3000);
    }
  }));
  await sleep(8000);
  const sum = (o) => people.reduce((a, p) => { for (const [k, v] of Object.entries(p.w[o])) a[k] = (a[k] || 0) + v; return a; }, {});
  const socks = people.flatMap((p) => p.w.sockets);
  const term = [];
  for (const i of [0, 8]) term.push({ person: i, ...(await terminal(people[i].page, `ten${run}p${i}x${Date.now() % 100000}`)) });
  await people[0].page.screenshot({ path: W + `ten4-${run}.png` }).catch(() => {});
  const rec = { run, allShownMs: Date.now() - t, shown: opened.filter((o) => o.shownMs !== null).length, opened, requests: people.reduce((a, p) => a + p.w.requests, 0), statuses: sum('statuses'), failed: sum('failed'),
    sockets: { made: socks.length, open: socks.filter((s) => !s.closed && s.framesIn > 0).length, errors: socks.filter((s) => s.error).length }, terminal: term, machine: await stop() };
  all.push(rec); console.log(JSON.stringify({ run, shown: rec.shown, reloads: opened.map((o) => o.reloads), shownMs: opened.map((o) => o.shownMs), req: rec.requests, statuses: rec.statuses, failed: rec.failed, sockets: rec.sockets, term, machine: rec.machine }));
  fs.writeFileSync(out, JSON.stringify(all, null, 1));
  for (const p of people) await p.ctx.close();
}
await browser.close();
