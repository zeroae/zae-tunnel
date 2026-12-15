import { stack, raw, recLog, HOSTS, PORTS, CRLF } from './lib.mjs';
const kind = process.argv[2];
const s = await stack(kind);
console.log(kind, 'started in', s.startMs, 'ms');
const { key } = await s.mint();
const get = (p, extra = '') => `GET ${p} HTTP/1.1${CRLF}Host: ${HOSTS.rec}${CRLF}Cookie: __Host-zae=${key}; other=1${CRLF}${extra}${CRLF}`;
for (const [n, b] of [['signed in', get('/ok')], ['no cookie', `GET /ok HTTP/1.1${CRLF}Host: ${HOSTS.rec}${CRLF}${CRLF}`], ['page load', `GET /ok HTTP/1.1${CRLF}Host: ${HOSTS.rec}${CRLF}Accept: text/html${CRLF}${CRLF}`], ['public', `GET /ok HTTP/1.1${CRLF}Host: ${HOSTS.pub}${CRLF}${CRLF}`]]) {
  const r = await raw(s.port, b);
  console.log('--', n, JSON.stringify(r.text.slice(0, 300)), r.closed);
}
console.log(JSON.stringify(await recLog(), null, 1).slice(0, 1500));
await s.stop();
