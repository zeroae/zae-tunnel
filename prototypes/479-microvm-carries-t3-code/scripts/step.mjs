// PROTOTYPE #479: at which number of open WebSockets an ordinary request is refused; and whether messages
// on open sockets count against it. usage: EP=.. TOKEN_FILE=.. node step.mjs <out.json> steps|frames
import fs from 'node:fs';
import { get, get2, h2session, wsOpen, echo, sleep, summary } from './lib.mjs';
const [out, mode] = process.argv.slice(2);
const socks = []; const r = [];
async function openTo(n, pace) { let refused = 0; while (socks.length < n && refused < 5) { const o = await wsOpen(); if (o.ok) { socks.push(o.ws); if (mode !== 'frames') { const t = setInterval(() => (o.ws.readyState === 1 ? o.ws.send('k') : clearInterval(t)), 25000); } } else { refused++; await sleep(2000); } await sleep(pace); } return refused; }
async function probe() {
  const h1 = []; for (let i = 0; i < 6; i++) { h1.push(await get('/ping')); await sleep(300); }
  const s = await h2session(); const h2 = []; for (let i = 0; i < 6; i++) { h2.push(await get2(s, '/ping')); await sleep(300); } s.close();
  return { h1: summary(h1).by, h2: summary(h2).by };
}
const beat = (ms) => setInterval(() => socks.forEach((x, i) => x.readyState === 1 && setTimeout(() => x.readyState === 1 && x.send('k'), (i * ms) / Math.max(1, socks.length))), ms);
if (mode === 'burst') { // one message on each of k open sockets at once, then requests at once: do messages count in a burst?
  for (const n of [50, 100, 160, 200]) {
    await openTo(n, 200); await sleep(5000);
    const idle = summary([await get('/ping'), await get('/ping'), await get('/ping')]).by;
    await sleep(3000);
    const echoed = (await Promise.all(socks.map((x) => echo(x)))).filter(Boolean).length;
    const after = []; for (let i = 0; i < 8; i++) { after.push(await get('/ping')); await sleep(i < 4 ? 0 : 1000); }
    r.push({ sockets: socks.filter((x) => x.readyState === 1).length, idle, echoedAtOnce: echoed, then: after.map((a) => a.status) });
    console.log(JSON.stringify(r.at(-1))); await sleep(5000);
  }
} else if (mode === 'steps') {
  for (const n of [50, 100, 120, 140, 145, 149, 150, 151, 155, 160, 180, 200]) {
    const refused = await openTo(n, 200); await sleep(3000);
    const p = await probe(); r.push({ open: socks.filter((x) => x.readyState === 1).length, wsRefused: refused, ...p });
    console.log(JSON.stringify(r.at(-1)));
  }
  // and down again: does it pass once below?
  for (const n of [155, 149, 140]) { while (socks.length > n) socks.pop().close(); await sleep(5000); r.push({ downTo: n, ...(await probe()) }); console.log(JSON.stringify(r.at(-1))); }
} else {
  await openTo(20, 200);
  for (const every of [2000, 1000, 500, 250, 100]) { // 20 sockets: 10, 20, 40, 80, 200 messages a second
    const t = beat(every); await sleep(10000);
    const p = await probe(); const echoed = (await Promise.all(socks.map((x) => echo(x)))).filter(Boolean).length;
    clearInterval(t); r.push({ sockets: socks.length, messagesASecond: (20 * 1000) / every, ...p, echoed }); console.log(JSON.stringify(r.at(-1))); await sleep(5000);
  }
}
fs.writeFileSync(out, JSON.stringify(r, null, 1)); socks.forEach((s) => s.close()); await sleep(1000); process.exit(0);
