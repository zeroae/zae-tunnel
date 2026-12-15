import fs from 'node:fs';
import { stack, HOSTS, raw, CRLF, PORTS } from './lib.mjs';
import { startT3, scratch } from './browser.mjs';
const kind = process.argv[2];
const dir = scratch(); const t3 = await startT3(dir);
const s = await stack(kind, { t3: true });
const { key } = await s.mint(HOSTS.desk);
const hs = (path, extra = []) => `GET ${path} HTTP/1.1${CRLF}Host: ${HOSTS.desk}:${PORTS.tls}${CRLF}Cookie: __Host-zae=${key}${CRLF}Connection: Upgrade${CRLF}Upgrade: websocket${CRLF}Sec-WebSocket-Version: 13${CRLF}Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==${CRLF}Origin: https://${HOSTS.desk}:${PORTS.tls}${CRLF}${extra.join(CRLF)}${CRLF}${CRLF}`;
for (const [n, p, port] of [['via edge', '/ws', s.port], ['direct to T3', '/ws', PORTS.t3]]) {
  const r = await raw(port, hs(p).replace(`Host: ${HOSTS.desk}:${PORTS.tls}`, n === 'direct to T3' ? `Host: 127.0.0.1:${PORTS.t3}` : `Host: ${HOSTS.desk}:${PORTS.tls}`), { quiet: 1500 });
  console.log(kind, n, JSON.stringify(r.text.slice(0, 400)), 'closed', r.closed);
}
await s.stop(); t3.kill('SIGTERM'); fs.rmSync(dir, { recursive: true, force: true });
