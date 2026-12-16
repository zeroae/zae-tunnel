// PROTOTYPE #480: N wakes from a stopped machine. node wake.mjs <get|post|ws> <n> <out.jsonl>
import { launch, context, url, now, sleep, load, log, redact, sleepMachine, ec2State, direct, sha, parts } from './lib.mjs';
const [kind, n, out] = process.argv.slice(2);
const browser = await launch();
const waker = (r) => { try { return r && JSON.parse(r.headers()['x-waker']); } catch { return null; } };
for (let i = 1; i <= Number(n); i++) {
  const rec = { kind, i };
  const ctx = await context(browser);
  const page = await ctx.newPage();
  const seen = []; // every answer to this page, in order
  page.on('response', (r) => seen.push({ at: now(), status: r.status(), path: new URL(r.url()).pathname, method: r.request().method(), waker: waker(r) }));
  try {
    if (kind !== 'get') { // the page is open before the machine sleeps
      const r = await page.goto(url('probe', '/form'), { timeout: 90000 });
      if (r.status() !== 200) throw new Error('form page ' + r.status());
    }
    rec.sleptAfter = await sleepMachine();
    rec.state = ec2State(); rec.load = load(); seen.length = 0;
    const t0 = (rec.t0 = now());
    if (kind === 'get') {
      const r = await page.goto(url('probe', '/'), { waitUntil: 'commit', timeout: 90000 });
      rec.end = now(); rec.status = r.status(); await page.waitForLoadState(); rec.title = await page.title();
    } else if (kind === 'post') {
      const id = `w${i}-${Date.now()}`;
      await page.evaluate((id) => (document.getElementById('id').value = id), id);
      const got = page.waitForResponse((r) => r.url().endsWith('/form-post') && r.status() !== 307, { timeout: 90000 });
      await page.evaluate(() => setTimeout(() => document.getElementById('f').submit(), 0));
      const r = await got;
      rec.end = now(); rec.status = r.status(); await page.waitForLoadState(); rec.shown = (await page.innerText('body')).slice(0, 60);
      const all = await (await direct('probe', '/form-log')).json();
      const mine = all.filter((x) => x.id === id), body = `id=${id}&text=${'x'.repeat(100 * 1024)}`;
      rec.app = { times: mine.length, bytes: mine[0]?.bytes, whole: mine[0]?.sha256 === sha(body) };
    } else {
      await page.evaluate(() => (window.tries.length = 0, window.go()));
      await page.waitForFunction(() => window.tries.some((t) => t.first), null, { timeout: 120000, polling: 100 });
      rec.end = now();
      rec.tries = await page.evaluate((t0) => window.tries.map((t) => ({ at: +(t.at / 1000 - t0).toFixed(2), closed: t.closed && +(t.closed / 1000 - t0).toFixed(2), code: t.code, first: t.first && +(t.first / 1000 - t0).toFixed(2) })), t0);
      rec.end = t0 + rec.tries.find((t) => t.first).first;
      rec.cookies = (await ctx.cookies()).some((c) => c.name === '__Host-zt-awake');
    }
    rec.total = +(rec.end - t0).toFixed(2);
    rec.seen = seen.filter((s) => s.path !== '/favicon.ico').map((s) => ({ at: +(s.at - t0).toFixed(2), status: s.status, method: s.method, path: s.path }));
    let w = seen.map((s) => s.waker).find((w) => w?.healthy);
    if (kind === 'ws' || !w) { // a WebSocket's answer shows no headers to the page: read the waker's own log
      await sleep(3000);
      const { wakerLines } = await import('./logs.mjs');
      const lines = wakerLines(t0 - 2);
      rec.wakers = lines.map((l) => ({ t0: +(l.t0 - t0).toFixed(2), state: l.state, started: !!l.startCall, ok: l.ok, upgrade: l.upgrade, t1: +(l.t1 - t0).toFixed(2) }));
      w = lines.find((l) => l.startCall && l.healthy) ?? lines.find((l) => l.healthy);
    }
    rec.parts = parts(w, t0, rec.end);
    rec.waker = w && { previous: w.previous, cold: w.cold, polls: w.polls, waitedForStop: w.waitedForStop, bodyBytes: w.bodyBytes };
  } catch (e) {
    rec.error = redact(e.message).slice(0, 300); rec.seen = seen.map((s) => [+(s.at - rec.t0).toFixed(2), s.status, s.path]);
  }
  log(out, rec);
  console.log(kind, i, rec.total ?? rec.error, rec.status ?? '', JSON.stringify(rec.app ?? ''), JSON.stringify(rec.parts ?? ''));
  await ctx.close();
}
await browser.close();
