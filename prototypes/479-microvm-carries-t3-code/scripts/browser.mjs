// PROTOTYPE #479: Chromium at the public names. The first visit to /__enter sets the secret as a cookie.
import fs from 'node:fs';
import { execFileSync } from 'node:child_process';
import { chromium } from '../work/node/node_modules/playwright-core/index.mjs';
export const SECRET = fs.readFileSync(new URL('../work/secret', import.meta.url), 'utf8').trim();
export const DOMAIN = 'proto479.dev.zeroae.com';
export const url = (n, p = '/') => `https://${n}.${DOMAIN}${p}`;
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
export const launch = () => chromium.launch({ headless: true });
/** A context with the secret's cookie for every name, as three first visits set it. */
export async function context(browser, opts = {}) {
  const ctx = await browser.newContext({ viewport: { width: 1300, height: 800 }, ...opts });
  const p = await ctx.newPage();
  for (const n of ['t3', 'probe', 'app']) await retry(async () => { const r = await p.goto(url(n, `/__enter?s=${SECRET}`)); if (r.status() === 403 || r.status() === 429 || r.status() >= 500) throw new Error("enter " + r.status()); });
  await p.close();
  return ctx;
}
export async function retry(f, n = 30) { for (let i = 1; ; i++) { try { return await f(); } catch (e) { if (i >= n) throw e; await sleep(1500); } } }
/** The edge's own figures, through CloudFront. */
export async function stats() {
  return retry(async () => { const r = await fetch(url('probe', '/__stats'), { headers: { 'x-proto-secret': SECRET } }); if (!r.ok) throw new Error('stats ' + r.status); return r.json(); });
}
export const redact = (s) => String(s).replaceAll(SECRET, '<secret>').replace(/(token=|#token=|s=)[^&\s"']+/g, '$1<redacted>').replace(/[A-Za-z0-9_-]{30,}/g, '<redacted>');
/** What a page asked for and what became of it. */
export function watch(page) {
  const w = { requests: 0, statuses: {}, failed: {}, bad: [], sockets: [], urls: {}, last: Date.now() };
  w.reset = () => { w.requests = 0; w.statuses = {}; w.failed = {}; w.bad = []; w.sockets = []; w.urls = {}; w.last = Date.now(); };
  page.on('request', (q) => { w.requests++; w.last = Date.now(); const u = new URL(q.url()).pathname; w.urls[u] = (w.urls[u] || 0) + 1; });
  page.on('response', (r) => { const s = r.status(); w.statuses[s] = (w.statuses[s] || 0) + 1; w.last = Date.now(); if (s >= 400) w.bad.push(`${s} ${redact(new URL(r.url()).pathname).slice(0, 90)}`); });
  page.on('requestfailed', (r) => { const e = r.failure()?.errorText || '?'; w.failed[e] = (w.failed[e] || 0) + 1; });
  page.on('websocket', (ws) => {
    const s = { path: redact(new URL(ws.url()).pathname), opened: Date.now(), closed: null, framesIn: 0, lastIn: 0, error: null };
    w.sockets.push(s);
    ws.on('close', () => (s.closed = Date.now()));
    ws.on('framereceived', () => { s.framesIn++; s.lastIn = Date.now(); });
    ws.on('socketerror', (e) => (s.error = redact(e).slice(0, 120)));
  });
  return w;
}
export const brief = (w) => ({ requests: w.requests, askedAgain: Object.values(w.urls).filter((n) => n > 1).length, statuses: w.statuses, failed: w.failed, bad: w.bad.length, badSample: [...new Set(w.bad)].slice(0, 6),
  sockets: { made: w.sockets.length, open: w.sockets.filter((s) => !s.closed && s.framesIn > 0).length, failed: w.sockets.filter((s) => s.error).length, errors: [...new Set(w.sockets.map((s) => s.error).filter(Boolean))].slice(0, 3) } });
export const docker = (cmd) => execFileSync('docker', ['exec', 'zae-proto479-device', 'bash', '-c', cmd], { encoding: 'utf8' });
export function pairLink() { // held in memory, never written
  const out = docker(`T3CODE_HOME=$HOME/t3home /opt/app/t3/t3 auth pairing create --base-dir $HOME/t3home --base-url ${url('t3', '').replace(/\/$/, '')} --label proto479 --ttl 30m --json`);
  const j = JSON.parse(out.slice(out.indexOf('{')));
  return j.pairUrl ?? j.url ?? Object.values(j).find((v) => typeof v === 'string' && v.includes('/pair'));
}
