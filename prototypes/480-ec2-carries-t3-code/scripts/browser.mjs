// PROTOTYPE #480 (479's): what a page asked for, the edge's figures, pairing, and the device container.
import { execFileSync, execFile } from 'node:child_process';
import { url, direct, redact, sleep, load } from './lib.mjs';
export { launch, context, url, redact, sleep, load, SECRET } from './lib.mjs';
export const CONTAINER = 'zae-proto480-device';
export async function stats() {
  for (let i = 0; ; i++) { try { const r = await direct('probe', '/__stats'); if (!r.ok) throw new Error('stats ' + r.status); return await r.json(); } catch (e) { if (i > 10) return { error: e.message }; await sleep(1000); } }
}
/** Samples the edge each second until stopped: least memory free, processor share, most connections. */
export function sampler() {
  const rows = []; let on = true;
  const run = (async () => { while (on) { const s = await stats(); if (!s.error) rows.push(s); await sleep(1000); } })();
  const cont = []; const t = setInterval(() => execFile('docker', ['stats', '--no-stream', '--format', '{{.CPUPerc}} {{.MemUsage}}', CONTAINER], (e, o) => !e && cont.push(o.trim())), 3000);
  return async () => {
    on = false; clearInterval(t); await run;
    const a = rows[0], b = rows.at(-1);
    return { samples: rows.length, memAvailMinMB: Math.min(...rows.map((r) => r.memAvailMB)), memTotalMB: a?.memTotalMB, edgeRssMaxKB: Math.max(...rows.map((r) => r.edgeRssKB)),
      cpuShare: a && +((b.cpuBusy - a.cpuBusy) / Math.max(1, b.cpuAll - a.cpuAll)).toFixed(3),
      cpuPeak: +Math.max(0, ...rows.slice(1).map((r, i) => (r.cpuBusy - rows[i].cpuBusy) / Math.max(1, r.cpuAll - rows[i].cpuAll))).toFixed(3),
      peakConns: b?.peakConns, errors: b && b.errors - a.errors, deviceCpuMax: Math.max(0, ...cont.map((c) => parseFloat(c))), deviceMem: cont.at(-1)?.split(' ')[1], load: load() };
  };
}
export function watch(page) {
  const w = { requests: 0, statuses: {}, failed: {}, bad: [], sockets: [], urls: {}, last: Date.now() };
  w.reset = () => { w.requests = 0; w.statuses = {}; w.failed = {}; w.bad = []; w.sockets = []; w.urls = {}; w.last = Date.now(); };
  page.on('request', (q) => { w.requests++; w.last = Date.now(); const u = new URL(q.url()).pathname; w.urls[u] = (w.urls[u] || 0) + 1; });
  page.on('response', (r) => { const s = r.status(); w.statuses[s] = (w.statuses[s] || 0) + 1; w.last = Date.now(); if (s >= 400) w.bad.push(`${s} ${redact(new URL(r.url()).pathname).slice(0, 90)}`); });
  page.on('requestfailed', (r) => { const e = r.failure()?.errorText || '?'; w.failed[e] = (w.failed[e] || 0) + 1; });
  page.on('websocket', (ws) => {
    const s = { path: redact(new URL(ws.url()).pathname), closed: null, framesIn: 0, error: null };
    w.sockets.push(s);
    ws.on('close', () => (s.closed = Date.now()));
    ws.on('framereceived', () => s.framesIn++);
    ws.on('socketerror', (e) => (s.error = redact(e).slice(0, 120)));
  });
  return w;
}
export const brief = (w) => ({ requests: w.requests, statuses: w.statuses, failed: w.failed, bad: w.bad.length, badSample: [...new Set(w.bad)].slice(0, 6),
  sockets: { made: w.sockets.length, open: w.sockets.filter((s) => !s.closed && s.framesIn > 0).length, failed: w.sockets.filter((s) => s.error).length } });
export const docker = (cmd, c = CONTAINER) => execFileSync('docker', ['exec', c, 'bash', '-c', cmd], { encoding: 'utf8' });
export function pairLink(c = CONTAINER, host = 't3') { // held in memory, never written
  const out = docker(`T3CODE_HOME=$HOME/t3home /opt/app/t3/t3 auth pairing create --base-dir $HOME/t3home --base-url ${url(host, '').replace(/\/$/, '')} --label proto480 --ttl 30m --json`, c);
  const j = JSON.parse(out.slice(out.indexOf('{')));
  return j.pairUrl ?? j.url ?? Object.values(j).find((v) => typeof v === 'string' && v.includes('/pair'));
}
