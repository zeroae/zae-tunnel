// PROTOTYPE #479: requests and WebSockets straight at a MicroVM's endpoint, with its token.
import https from 'node:https';
import http2 from 'node:http2';
import fs from 'node:fs';
import WebSocket from '../work/node/node_modules/ws/wrapper.mjs';

export const EP = process.env.EP;
const TOKEN = fs.readFileSync(process.env.TOKEN_FILE, 'utf8').trim();
export const auth = { 'x-aws-proxy-auth': TOKEN };
const extra = process.env.EXTRA_SECRET ? { 'x-proto-secret': fs.readFileSync(process.env.EXTRA_SECRET, 'utf8').trim() } : {};
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const now = () => performance.now();
const pick = (h) => Object.fromEntries(Object.entries(h).filter(([k]) => /x-amzn|retry|server|content-type|^:status/i.test(k) && k !== 'x-amzn-requestid'));

/** One GET over HTTP/1.1. agent=false is a connection of its own. */
export function get(path, agent = false, timeout = 30000) {
  const t = now();
  return new Promise((res) => {
    const q = https.request({ host: EP, path, headers: { ...auth, ...extra }, agent, timeout }, (r) => {
      let b = ''; r.on('data', (d) => (b += d));
      r.on('end', () => res({ status: r.statusCode, ms: now() - t, body: b.slice(0, 600), headers: pick(r.headers) }));
      r.on('error', (e) => res({ status: 'ERR', ms: now() - t, error: e.code || e.message }));
    });
    q.on('timeout', () => q.destroy(new Error('timeout')));
    q.on('error', (e) => res({ status: 'ERR', ms: now() - t, error: e.code || e.message }));
    q.end();
  });
}
export function h2session() {
  return new Promise((res, rej) => {
    const s = http2.connect('https://' + EP);
    s.on('error', rej);
    s.once('remoteSettings', () => res(s));
  });
}
export function get2(s, path, timeout = 30000) {
  const t = now();
  return new Promise((res) => {
    let status = 'ERR', headers = {}, b = '';
    let q;
    try { q = s.request({ ':path': path, ...auth }); } catch (e) { return res({ status: 'ERR', ms: 0, error: e.code || e.message }); }
    const timer = setTimeout(() => q.close(8), timeout);
    q.on('response', (h) => { status = h[':status']; headers = pick(h); });
    q.on('data', (d) => (b += d));
    q.on('error', () => {});
    q.on('close', () => { clearTimeout(timer); res({ status, ms: now() - t, body: b.slice(0, 600), headers, rst: q.rstCode || undefined }); });
    q.end();
  });
}
export function wsOpen(path = '/ws') {
  const t = now();
  return new Promise((res) => {
    const w = new WebSocket(`wss://${EP}${path}`, { headers: auth, handshakeTimeout: 15000 });
    w.on('open', () => { w.ms = now() - t; res({ ok: true, ws: w }); });
    w.on('unexpected-response', (q, r) => {
      let b = ''; r.on('data', (d) => (b += d));
      r.on('end', () => { res({ ok: false, status: r.statusCode, headers: pick(r.headers), body: b.slice(0, 300), ms: now() - t }); q.destroy(); });
    });
    w.on('error', (e) => res({ ok: false, status: 'ERR', error: e.code || e.message, ms: now() - t }));
    w.on('close', (c, why) => { w.closedWith = `${c} ${why}`.trim(); });
  });
}
/** Sends one message on a socket and waits for its echo. */
export function echo(w, timeout = 8000) {
  return new Promise((res) => {
    if (w.readyState !== 1) return res(false);
    const m = Math.random().toString(36).slice(2);
    const timer = setTimeout(() => res(false), timeout);
    const on = (d) => { if (String(d) === m) { clearTimeout(timer); w.off('message', on); res(true); } };
    w.on('message', on); w.send(m);
  });
}
export const pct = (a, p) => { const s = [...a].sort((x, y) => x - y); return s.length ? Math.round(s[Math.min(s.length - 1, Math.floor((p / 100) * s.length))]) : null; };
export function summary(rs) {
  const by = {};
  for (const r of rs) { const k = String(r.status) + (r.error ? ':' + r.error : '') + (r.rst ? ':rst' + r.rst : ''); by[k] = (by[k] || 0) + 1; }
  const ok = rs.filter((r) => r.status === 200).map((r) => r.ms);
  const bad = rs.find((r) => r.status !== 200);
  return { n: rs.length, by, p50: pct(ok, 50), p95: pct(ok, 95), max: pct(ok, 100), firstBad: bad && { status: bad.status, headers: bad.headers, body: bad.body, error: bad.error } };
}
