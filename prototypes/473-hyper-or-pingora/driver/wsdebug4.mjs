import { stack, HOSTS, raw, CRLF, sleep } from './lib.mjs';
const kind = process.argv[2];
const s = await stack(kind, { probe: true });
const kp = (await s.mint(HOSTS.probe)).key, kr = (await s.mint(HOSTS.rec)).key;
const hs = (host, key, path) => `GET ${path} HTTP/1.1${CRLF}Host: ${host}${CRLF}Cookie: __Host-zae=${key}${CRLF}Connection: Upgrade${CRLF}Upgrade: websocket${CRLF}Sec-WebSocket-Version: 13${CRLF}Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==${CRLF}${CRLF}`;
const get = (host, key, path) => `GET ${path} HTTP/1.1${CRLF}Host: ${host}${CRLF}Cookie: __Host-zae=${key}${CRLF}${CRLF}`;
const steps = [['GET whoami', get(HOSTS.probe, kp, '/whoami')], ['GET whoami', get(HOSTS.probe, kp, '/whoami')], ['WS rec', hs(HOSTS.rec, kr, '/upgrade')], ['WS probe', hs(HOSTS.probe, kp, '/ws')], ['WS probe', hs(HOSTS.probe, kp, '/ws')]];
for (const [n, b] of steps) { const r = await raw(s.port, b, { quiet: 400 }); console.log(n, JSON.stringify(r.text.slice(0, 50)), r.ms); }
await sleep(3000);
const r = await raw(s.port, hs(HOSTS.probe, kp, '/ws'), { quiet: 400 }); console.log('WS probe after 3 s idle', JSON.stringify(r.text.slice(0, 50)));
await s.stop();
