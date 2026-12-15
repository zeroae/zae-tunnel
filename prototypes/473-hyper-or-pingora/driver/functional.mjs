// PROTOTYPE (#473): the 459 functional checks, in Chromium, through the hyper or the Pingora edge, signed in at the fake sign-in host.
// node functional.mjs <hyper|pingora>
import fs from 'node:fs';
import { stack, sleep } from './lib.mjs';
import { tlsTerm, launch, url, visit } from './browser.mjs';
const [kind] = process.argv.slice(2);
const mode = 'pass';
const s = await stack(kind, { probe: true });
const term = await tlsTerm(s.port);
const browser = await launch();
const ctx = await browser.newContext({ ignoreHTTPSErrors: true });
const page = await ctx.newPage();
const out = { kind, probe: {}, testapp: {} };
const run = async (o, name, fn) => { const t = Date.now(); try { o[name] = { ok: true, ...(await fn()), ms: Date.now() - t }; } catch (e) { o[name] = { ok: false, error: String(e).slice(0, 300), ms: Date.now() - t }; } };

await visit(page, 'probe');
out.signIn = { cookies: (await ctx.cookies()).map((c) => ({ name: c.name, host: c.domain, secure: c.secure, httpOnly: c.httpOnly, sameSite: c.sameSite, path: c.path })) };
await run(out.probe, 'page', async () => ({ title: await page.title(), status: 200 }));
await run(out.probe, 'headers_seen_by_app_GET', () => page.evaluate(async () => (await fetch('/whoami')).json()));
await run(out.probe, 'headers_seen_by_app_POST', () => page.evaluate(async () => (await fetch('/whoami', { method: 'POST', body: 'x' })).json()));
await run(out.probe, 'stream', () => page.evaluate(async () => {
  const r = await fetch('/stream'); const rd = r.body.getReader(); const times = []; let n = 0;
  for (;;) { const { done, value } = await rd.read(); if (done) break; times.push(Math.round(performance.now())); n += value.length; }
  return { reads: times.length, spreadMs: times.at(-1) - times[0], bytes: n, streamed: times.at(-1) - times[0] > 2000 };
}));
await run(out.probe, 'sse', () => page.evaluate(() => new Promise((res, rej) => {
  const es = new EventSource('/sse'); const t = []; es.onmessage = () => { t.push(performance.now()); if (t.length === 4) { es.close(); res({ events: 4, spreadMs: Math.round(t[3] - t[0]) }); } };
  es.onerror = () => { if (t.length < 4) { es.close(); rej(new Error('sse error after ' + t.length)); } }; setTimeout(() => rej(new Error('timeout')), 8000);
})));
await run(out.probe, 'upload_20MB', () => page.evaluate(async () => {
  const buf = new Uint8Array(20 * 1024 * 1024); for (let i = 0; i < buf.length; i += 65536) crypto.getRandomValues(buf.subarray(i, i + 65536));
  const sha = [...new Uint8Array(await crypto.subtle.digest('SHA-256', buf))].map(b => b.toString(16).padStart(2, '0')).join('');
  const t = performance.now(); const r = await (await fetch('/upload', { method: 'POST', body: buf })).json();
  return { bytes: r.bytes, shaMatches: r.sha256 === sha, sentMs: Math.round(performance.now() - t) };
}));
await run(out.probe, 'range', () => page.evaluate(async () => {
  const r = await fetch('/media', { headers: { Range: 'bytes=100-199' } }); const b = new Uint8Array(await r.arrayBuffer());
  const full = new Uint8Array(await (await fetch('/media')).arrayBuffer());
  const sha = [...new Uint8Array(await crypto.subtle.digest('SHA-256', full))].map(x => x.toString(16).padStart(2, '0')).join('');
  const want = await (await fetch('/media-sha')).text();
  const same = b.every((v, i) => v === full[100 + i]);
  return { status: r.status, contentRange: r.headers.get('content-range'), len: b.length, rangeMatchesFull: same, fullShaMatches: sha === want };
}));
await run(out.probe, 'websocket', () => page.evaluate(() => new Promise((res, rej) => {
  const ws = new WebSocket(`wss://${location.host}/ws`); ws.binaryType = 'arraybuffer'; let hello, echoed = 0, big = false;
  ws.onmessage = (m) => {
    if (typeof m.data === 'string') {
      if (m.data === 'ping-text') { echoed++; const b = new Uint8Array(1_000_000); for (let i = 0; i < b.length; i += 65536) crypto.getRandomValues(b.subarray(i, i + 65536)); window.__b = b; ws.send(b); return; }
      const j = JSON.parse(m.data); if (j.hello) { hello = j; ws.send('ping-text'); }
    } else { big = m.data.byteLength === 1_000_000 && new Uint8Array(m.data).every((v, i) => v === window.__b[i]); res({ hello, echoedText: echoed, binary1MB: big }); ws.close(); }
  };
  ws.onerror = () => rej(new Error('websocket error')); setTimeout(() => rej(new Error('timeout')), 10000);
})));

// the test app (examples/test-app): /source/N chunked, /sink, /websocket
await visit(page, 'app', '/none');
await run(out.testapp, 'source_5MB', () => page.evaluate(async () => {
  const r = await fetch('/source/5000000'); const b = new Uint8Array(await r.arrayBuffer()); const dv = new DataView(b.buffer);
  let ok = b.length === 5000000; for (let i = 0; i + 8 <= b.length; i += 8 * 997) ok &&= Number(dv.getBigUint64(i, true)) === i / 8;
  return { status: r.status, bytes: b.length, patternOk: ok, chunked: !r.headers.get('content-length') };
}));
await run(out.testapp, 'sink_20MB', () => page.evaluate(async () => {
  const buf = new Uint8Array(20 * 1024 * 1024); for (let i = 0; i < buf.length; i += 65536) crypto.getRandomValues(buf.subarray(i, i + 65536));
  const sha = [...new Uint8Array(await crypto.subtle.digest('SHA-256', buf))].map(b => b.toString(16).padStart(2, '0')).join('');
  const t = await (await fetch('/sink', { method: 'POST', body: buf })).text(); return { report: t.trim().slice(0, 20), matches: t.trim() === `${buf.length} ${sha}` };
}));
await run(out.testapp, 'websocket_echo', () => page.evaluate(() => new Promise((res, rej) => {
  const ws = new WebSocket(`wss://${location.host}/websocket`); ws.onopen = () => ws.send('hello-test-app');
  ws.onmessage = (m) => { res({ echoed: m.data }); ws.close(); }; ws.onerror = () => rej(new Error('websocket error')); setTimeout(() => rej(new Error('timeout')), 10000);
})));
fs.writeFileSync(`../results/functional-${kind}.json`, JSON.stringify(out, null, 2));
console.log(JSON.stringify(out, null, 1));
await browser.close(); term.close(); await s.stop();
