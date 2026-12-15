import { stack, raw, recLog, HOSTS, CRLF } from './lib.mjs';
const kind = process.argv[2]; const s = await stack(kind); const { key } = await s.mint();
for (const [n, conn] of [['Connection: Host', 'Host'], ['Connection: Content-Length', 'Content-Length'], ['Connection: X-Nothing', 'X-Nothing']]) {
  await recLog('reset');
  const r = await raw(s.port, `POST /ok HTTP/1.1${CRLF}Host: ${HOSTS.rec}${CRLF}Cookie: __Host-zae=${key}${CRLF}Connection: ${conn}${CRLF}Content-Length: 5${CRLF}${CRLF}hello`, { quiet: 500 });
  const a = await recLog();
  console.log(kind, n, '->', JSON.stringify(r.text.replace(/date: [^\r]*\r\n/i, '').slice(0, 120)), '| app:', a.map((x) => x.raw.slice(0, 160)));
}
await s.stop();
