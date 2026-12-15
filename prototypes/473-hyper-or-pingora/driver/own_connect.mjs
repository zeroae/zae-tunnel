import { stack, raw, statuses, HOSTS, CRLF } from './lib.mjs';
const kind = process.argv[2];
const s = await stack(kind, { env: { EDGE_OWN: '1', EDGE_TEST_CONNECT_DELAY_MS: '8000', EDGE_CONNECT_TIMEOUT_MS: '2000' } });
const { key } = await s.mint();
const v = await raw(s.port, `GET /ok HTTP/1.1${CRLF}Host: ${HOSTS.rec}${CRLF}Cookie: __Host-zae=${key}${CRLF}${CRLF}`, { quiet: 12000, max: 12000 });
console.log(kind, 'slow-connect with our own timeout (EDGE_OWN=1):', JSON.stringify({ statuses: statuses(v.text), answeredAtMs: v.firstMs }));
await s.stop();
