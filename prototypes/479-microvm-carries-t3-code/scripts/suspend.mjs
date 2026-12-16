// PROTOTYPE #479: suspend the MicroVM under two open tabs and watch them come back; or, with `long <min>`,
// close the tabs, keep it suspended for that long, then open one. node suspend.mjs <out.json> <id> tabs|long [min]
import fs from 'node:fs';
import { launch, context, watch, stats, sleep, redact } from './browser.mjs';
import { open, terminal, text, aws, sessions } from './common.mjs';
const [out, id, mode, min = '22'] = process.argv.slice(2);
const state = () => JSON.parse(aws('lambda-microvms', 'get-microvm', '--microvm-identifier', id)).state;
const r = { mode };
const browser = await launch(); const ctx = await context(browser, { storageState: 'work/state.json' });
await sleep(60000);
const pages = [await ctx.newPage(), await ctx.newPage()]; const ws = pages.map(watch);
r.opened = []; for (const p of pages) r.opened.push(await open(p));
r.terminalBefore = await terminal(pages[0], `sb${Date.now() % 100000}`);
await sleep(15000);
r.sessionsBefore = sessions(); r.edgeBefore = await stats();
if (mode === 'long') { for (const p of pages) await p.close(); await sleep(3000); }
ws.forEach((w) => w.reset && w.sockets.forEach(() => {}));
const socketsBefore = ws.map((w) => w.sockets.length);
const t0 = Date.now(); const at = () => +((Date.now() - t0) / 1000).toFixed(1);
aws('lambda-microvms', 'suspend-microvm', '--microvm-identifier', id);
r.timeline = [];
if (mode === 'tabs') {
  let last = '';
  while (at() < 120) {
    const screen = await Promise.all(pages.map(async (p) => (await text(p)).split('\n').filter((l) => /connect|reconnect|offline|lost|wrong|error|retry|rate/i.test(l)).join(' | ').slice(0, 140)));
    const row = { socketsClosed: ws.map((w, i) => w.sockets.slice(0, socketsBefore[i]).filter((s) => s.closed).length), socketsNew: ws.map((w, i) => w.sockets.slice(socketsBefore[i]).filter((s) => s.framesIn > 0 && !s.closed).length), screen, state: state() };
    const key = JSON.stringify(row);
    if (key !== last) { r.timeline.push({ s: at(), ...row }); last = key; if (r.timeline.length <= 8) await pages[0].screenshot({ path: `work/susp-${r.timeline.length}.png` }).catch(() => {}); }
    if (at() > 20 && row.state === 'RUNNING' && row.socketsNew.every((n) => n > 0) && row.screen.every((x) => !/reconnect|connecting/i.test(x))) break;
    await sleep(500);
  }
  r.backAfterS = at();
  r.terminalAfter = await terminal(pages[0], `sa${Date.now() % 100000}`);
  r.terminalAfterOtherTab = await terminal(pages[1], `sc${Date.now() % 100000}`);
} else {
  while (state() !== 'SUSPENDED' && at() < 60) await sleep(1000);
  r.suspendedAfterS = at();
  await sleep(Number(min) * 60000);
  r.stateAfterWait = state(); r.sessionsSuspended = sessions();
  const p = await ctx.newPage(); watch(p);
  const t1 = Date.now();
  r.reopened = await open(p); r.reopenedMs = Date.now() - t1;
  r.terminalAfter = await terminal(p, `la${Date.now() % 100000}`);
  await p.screenshot({ path: 'work/long.png' });
}
r.sessionsAfter = sessions(); r.edgeAfter = await stats();
r.watch = ws.map((w) => ({ bad: w.bad.length, failed: w.failed, sockets: w.sockets.map((s) => ({ closed: !!s.closed, frames: s.framesIn > 0, error: s.error })) }));
fs.writeFileSync(out, JSON.stringify(r, null, 1));
console.log(JSON.stringify({ ...r, watch: undefined }));
await browser.close();
