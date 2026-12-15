import { stack, HOSTS, raw, CRLF } from './lib.mjs';
const kind = process.argv[2];
const s = await stack(kind, { probe: true });
const { key } = await s.mint(HOSTS.probe);
const hs = (extra = []) => `GET /ws HTTP/1.1${CRLF}Host: ${HOSTS.probe}${CRLF}Cookie: __Host-zae=${key}${CRLF}Connection: Upgrade${CRLF}Upgrade: websocket${CRLF}Sec-WebSocket-Version: 13${CRLF}Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==${CRLF}${extra.join(CRLF)}${extra.length ? CRLF : ''}${CRLF}`;
for (let i = 0; i < 6; i++) {
  const r = await raw(s.port, hs(i % 2 ? ['Origin: https://probe.tunnels.test:28443'] : []), { quiet: 500 });
  console.log(i % 2 ? 'with Origin' : 'no Origin  ', JSON.stringify(r.text.slice(0, 120)));
}
await s.stop();
