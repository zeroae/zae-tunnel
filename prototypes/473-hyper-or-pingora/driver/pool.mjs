// PROTOTYPE (#473): does an edge leave streams to the device open after a request is done? 50 requests, then count the app's open connections.
import fs from 'node:fs';
import { stack, raw, recLog, HOSTS, CRLF, sleep } from './lib.mjs';
const kind = process.argv[2]; const wait = Number(process.argv[3] ?? 0);
const s = await stack(kind); const k = (await s.mint()).key;
await recLog('reset');
for (let i = 0; i < 50; i++) await raw(s.port, `GET /ok HTTP/1.1${CRLF}Host: ${HOSTS.rec}${CRLF}Cookie: __Host-zae=${k}${CRLF}Connection: close${CRLF}${CRLF}`, { quiet: 50 });
const open = async () => { const l = await recLog(); return { connections: l.filter((x) => x.bytes).length, stillOpen: l.filter((x) => x.bytes && x.closed_ms === null).length, reusedByLaterRequests: l.filter((x) => x.requests.length > 1).length }; };
const out = { kind, after1s: (await sleep(1000), await open()) };
if (wait) { await sleep(wait * 1000); out[`after${wait}s`] = await open(); }
console.log(JSON.stringify(out));
fs.appendFileSync(new URL('../results/pool.jsonl', import.meta.url), JSON.stringify(out) + '\n');
await s.stop();
