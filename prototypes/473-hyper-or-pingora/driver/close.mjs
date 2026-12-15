// PROTOTYPE (#473): a control call ends one session; its open streams and upgraded connections close, the others live on.
//   node close.mjs <hyper|pingora>
import fs from 'node:fs';
import net from 'node:net';
import { stack, recLog, HOSTS, CRLF, sleep } from './lib.mjs';

const kind = process.argv[2];
const N = 20;
const s = await stack(kind);
const A = await s.mint(HOSTS.rec, 'alice'), B = await s.mint(HOSTS.rec, 'bob');
const WS = ['Connection: Upgrade', 'Upgrade: websocket', 'Sec-WebSocket-Version: 13', 'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ=='];
function open(key, path, extra = []) {
  return new Promise((res) => {
    const c = net.connect(s.port, '127.0.0.1'); const o = { c, got: '', closedAt: null, bytes: 0 };
    c.on('data', (d) => { o.got += d.toString('latin1'); o.bytes += d.length; o.last = Date.now(); if (!o.opened && /\r\n\r\n/.test(o.got)) { o.opened = true; res(o); } });
    c.on('close', () => { o.closedAt = Date.now(); if (!o.opened) res(o); });
    c.on('error', () => {});
    c.write(`GET ${path} HTTP/1.1${CRLF}Host: ${HOSTS.rec}${CRLF}Cookie: __Host-zae=${key}${CRLF}${[...extra].join(CRLF)}${CRLF}${CRLF}`);
  });
}
const mk = async (key, n, path, extra) => Promise.all(Array.from({ length: n }, () => open(key, path, extra)));
await recLog('reset');
const aWs = await mk(A.key, N, '/upgrade', WS), bWs = await mk(B.key, N, '/upgrade', WS);
const aStream = await mk(A.key, 5, '/hang'), bStream = await mk(B.key, 5, '/hang');
await sleep(500);
const before = await recLog();
const tAsk = Date.now();
const answer = await s.end(A.id);
const tEnded = Date.now();
await sleep(1500);
const ms = (xs) => xs.map((o) => (o.closedAt ? o.closedAt - tAsk : null));
const closedA = ms([...aWs, ...aStream]), closedB = ms([...bWs, ...bStream]);
// the other session still works: echo on one of its upgraded connections, and its streams still flow
const b0 = bWs[0]; const before0 = b0.bytes; b0.c.write('still here'); await sleep(400);
const echoed = b0.bytes > before0;
const after = await recLog();
const openApp = (l) => l.filter((x) => x.bytes > 0 && x.closed_ms === null).length;
const res = {
  kind, endAnswer: answer, controlCallMs: tEnded - tAsk,
  sessionA: { connections: closedA.length, closedWithin1s: closedA.filter((x) => x !== null && x <= 1000).length, slowestMs: Math.max(...closedA.map((x) => x ?? 1e9)), medianMs: closedA.sort((a, b) => a - b)[Math.floor(closedA.length / 2)] },
  sessionB: { connections: closedB.length, stillOpen: closedB.filter((x) => x === null).length, echoAfterEnd: echoed },
  appSide: { openBefore: openApp(before), openAfter: openApp(after) },
  visitorSawCloseFrameOrEof: 'tcp close',
};
console.log(JSON.stringify(res, null, 1));
fs.writeFileSync(new URL(`../results/close-${kind}.json`, import.meta.url), JSON.stringify(res, null, 1));
for (const o of [...aWs, ...bWs, ...aStream, ...bStream]) o.c.destroy();
await s.stop();
