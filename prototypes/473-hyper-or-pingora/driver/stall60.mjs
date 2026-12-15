import fs from 'node:fs';
import { stack, raw, HOSTS, CRLF } from './lib.mjs';
const kind = process.argv[2];
const s = await stack(kind);
const v = await raw(s.port, `GET /ok HTTP/1.1${CRLF}Host: ${HOSTS.rec}${CRLF}`, { quiet: 80000, max: 80000 });
const out = { kind, test: 'head stalls, nothing more sent, no edge timeout set (EDGE_HEADER_TIMEOUT_MS unset)', closedAtMs: v.ms, closed: v.closed, got: v.text.slice(0, 80) };
console.log(JSON.stringify(out)); fs.appendFileSync(new URL('../results/stall.jsonl', import.meta.url), JSON.stringify(out) + '\n');
await s.stop();
