// PROTOTYPE (#473): visitors who leave, apps that stall, timeouts. One edge, short timeouts (3 s) where the library lets us set them.
//   node leave.mjs <hyper|pingora> [ENV=VALUE...]
import fs from 'node:fs';
import net from 'node:net';
import { stack, raw, recLog, statuses, HOSTS, CRLF, sleep } from './lib.mjs';

const [kind, ...envs] = process.argv.slice(2);
const env = Object.fromEntries(envs.map((e) => e.split('=')));
const out = { kind, env, cases: {} };
const rec = (name, v) => { out.cases[name] = v; console.log(kind, name, JSON.stringify(v)); };

async function withStack(extra, fn) {
  const s = await stack(kind, { env: { EDGE_RESPONSE_TIMEOUT_MS: '3000', EDGE_CONNECT_TIMEOUT_MS: '2000', EDGE_HEADER_TIMEOUT_MS: '3000', ...env, ...extra } });
  try { await fn(s, (await s.mint()).key); } finally { await s.stop(); }
}
const head = (key, line, extra = []) => `${line}${CRLF}Host: ${HOSTS.rec}${CRLF}Cookie: __Host-zae=${key}${CRLF}${extra.join(CRLF)}${extra.length ? CRLF : ''}${CRLF}`;
const closedAt = async (n) => { const l = await recLog(); return l.filter((x) => x.bytes > 0).map((x) => x.closed_ms !== null); };

await withStack({}, async (s, key) => {
  // the visitor leaves in the middle of a response that never ends
  await recLog('reset');
  await raw(s.port, head(key, 'GET /hang HTTP/1.1'), { quiet: 5000, max: 700 });
  const t0 = Date.now();
  await sleep(500); const a = await closedAt();
  await sleep(1500); const b = await closedAt();
  rec('leave-during-response', { appConnClosed_500ms: a, appConnClosed_2s: b });
  // the visitor leaves in the middle of an upload (10 MB declared, 300 KB sent)
  await recLog('reset');
  await raw(s.port, [head(key, 'POST /ok HTTP/1.1', ['Content-Length: 10000000']), [100, 'A'.repeat(300000)]], { quiet: 5000, max: 900 });
  await sleep(500); const c = await closedAt(); await sleep(1500); const d = await closedAt();
  rec('leave-during-upload', { appConnClosed_500ms: c, appConnClosed_2s: d });
  // the visitor leaves an open WebSocket-like stream
  await recLog('reset');
  await raw(s.port, head(key, 'GET /upgrade HTTP/1.1', ['Connection: Upgrade', 'Upgrade: websocket', 'Sec-WebSocket-Version: 13', 'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==']), { quiet: 5000, max: 900 });
  await sleep(500); const e = await closedAt(); await sleep(1500); const f = await closedAt();
  rec('leave-during-upgraded', { appConnClosed_500ms: e, appConnClosed_2s: f });
  // the app answers nothing
  await recLog('reset');
  const t1 = Date.now();
  const v = await raw(s.port, head(key, 'GET /silent HTTP/1.1'), { quiet: 12000, max: 12000 });
  rec('app-silent (response timeout set to 3 s)', { statuses: statuses(v.text), answeredAtMs: v.firstMs, closedAtMs: v.ms, closed: v.closed });
  // an upload that stalls: 100 bytes declared, 10 sent
  await recLog('reset');
  const v2 = await raw(s.port, [head(key, 'POST /ok HTTP/1.1', ['Content-Length: 100']), [200, 'A'.repeat(10)]], { quiet: 9000, max: 9000 });
  rec('upload-stalls (9 s watched)', { statuses: statuses(v2.text), answeredAtMs: v2.firstMs, closedAtMs: v2.ms, closed: v2.closed });
  // headers that stall: the head is never finished
  const v3 = await raw(s.port, `GET /ok HTTP/1.1${CRLF}Host: ${HOSTS.rec}${CRLF}`, { quiet: 12000, max: 12000 });
  rec('head-stalls (12 s watched; header timeout set to 3 s where settable)', { statuses: statuses(v3.text), answeredAtMs: v3.firstMs, closedAtMs: v3.ms, closed: v3.closed, got: v3.text.slice(0, 40) });
  // headers that are dripped, one byte a second
  const drip = [`GET /ok HTTP/1.1${CRLF}Host: ${HOSTS.rec}${CRLF}X-Slow: `, ...Array.from({ length: 14 }, () => [1000, 'a'])];
  const v4 = await raw(s.port, drip, { quiet: 20000, max: 16000 });
  rec('head-dripped, one byte a second (16 s watched)', { statuses: statuses(v4.text), answeredAtMs: v4.firstMs, closedAtMs: v4.ms, closed: v4.closed, got: v4.text.slice(0, 40) });
  // after the headers, a body dripped
  const v5 = await raw(s.port, [head(key, 'POST /ok HTTP/1.1', ['Content-Length: 100']), ...Array.from({ length: 8 }, () => [1000, 'a'])], { quiet: 20000, max: 9000 });
  rec('body-dripped, one byte a second (9 s watched)', { statuses: statuses(v5.text), answeredAtMs: v5.firstMs, closedAtMs: v5.ms, closed: v5.closed });
});

// the tunnel is slow to connect: 8 s of waiting before the broker is asked, 2 s allowed
await withStack({ EDGE_TEST_CONNECT_DELAY_MS: '8000' }, async (s, key) => {
  const v = await raw(s.port, head(key, 'GET /ok HTTP/1.1'), { quiet: 12000, max: 12000 });
  rec('slow-connect (8 s delay, 2 s allowed)', { statuses: statuses(v.text), answeredAtMs: v.firstMs, closedAtMs: v.ms, text: v.text.slice(0, 60).replace(/\r\n/g, ' ') });
});
fs.writeFileSync(new URL(`../results/leave-${kind}.json`, import.meta.url), JSON.stringify(out, null, 1));
