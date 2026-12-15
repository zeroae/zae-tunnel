// PROTOTYPE #479: what counts against the limit of 200: HTTP/2 streams, requests in flight, idle connections?
import fs from 'node:fs';
import https from 'node:https';
import { get, get2, h2session, wsOpen, sleep, summary } from './lib.mjs';
const out = process.argv[2]; const socks = []; const r = {};
const openTo = async (n) => { while (socks.length < n) { const o = await wsOpen(); if (!o.ok) { await sleep(2000); continue; } socks.push(o.ws); const t = setInterval(() => (o.ws.readyState === 1 ? o.ws.send('k') : clearInterval(t)), 25000); await sleep(120); } };
const stats = async () => JSON.parse((await get('/stats?reset=1')).body);
// 1. 180 WebSockets, then 40 slow requests as streams of one HTTP/2 connection, started 100 ms apart
await openTo(180); await sleep(5000); await stats();
let s = await h2session();
let p = []; for (let i = 0; i < 40; i++) { p.push(get2(s, '/ping?ms=8000')); await sleep(100); }
let rs = await Promise.all(p); r.ws180_h2streams40 = { ...summary(rs).by, order: rs.map((x) => (x.status === 200 ? '.' : 'x')).join('') }; s.close();
r.peakAtServer1 = (await stats()).peakInflight; await sleep(4000);
// 2. the same with 40 HTTP/1.1 connections
p = []; for (let i = 0; i < 40; i++) { p.push(get('/ping?ms=8000')); await sleep(100); }
rs = await Promise.all(p); r.ws180_h1conns40 = { ...summary(rs).by, order: rs.map((x) => (x.status === 200 ? '.' : 'x')).join('') };
await sleep(4000);
// 3. 180 WebSockets and 50 idle keep-alive connections (each has made one request), then a request
const agent = new https.Agent({ keepAlive: true, maxSockets: 50 });
p = []; for (let i = 0; i < 50; i++) { p.push(get('/ping?ms=500', agent)); await sleep(100); }
rs = await Promise.all(p); await sleep(2000);
r.ws180_after50idleConns = { first: summary(rs).by, idle: Object.values(agent.freeSockets).flat().length, then: summary([await get('/ping'), await get('/ping'), await get('/ping')]).by };
agent.destroy();
// 4. no WebSockets: slow requests alone, on three HTTP/2 connections of 100 streams at most, 40 a second
socks.forEach((x) => x.close()); socks.length = 0; await sleep(8000); await stats();
const ss = [await h2session(), await h2session(), await h2session()];
p = []; for (let i = 0; i < 240; i++) { p.push(get2(ss[i % 3], '/ping?ms=15000', 40000)); await sleep(50); }
rs = await Promise.all(p); r.noWs_h2streams240 = { ...summary(rs).by, firstBad: summary(rs).firstBad, firstBadAt: rs.findIndex((x) => x.status !== 200) };
ss.forEach((x) => x.close());
r.peakAtServer4 = (await stats()).peakInflight;
fs.writeFileSync(out, JSON.stringify(r, null, 1)); console.log(JSON.stringify(r)); process.exit(0);
