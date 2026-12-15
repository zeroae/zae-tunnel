import { setup, startB, sleep, launch, pairLink, redact, T3_PORT, T3, t3Env, scratch, PUBLIC_PORT } from './lib.mjs';
import { execFileSync } from 'node:child_process';
import path from 'node:path';
const env = await setup({ t3: true }); const edge = startB({}, env.ends); await sleep(2000);
const browser = await launch(); 
const show = (cs) => cs.map(c => ({ name: c.name.replace(/_[0-9a-f]{6,}$/, '_<id>'), domain: c.domain, httpOnly: c.httpOnly, secure: c.secure, sameSite: c.sameSite, days: Math.round((c.expires - Date.now() / 1000) / 86400) }));
// directly at the app, no proxy
const link = (base) => JSON.parse(execFileSync(T3, ['auth', 'pairing', 'create', '--base-dir', path.join(scratch, 't3home'), '--base-url', base, '--ttl', '10m', '--json'], { env: t3Env(), encoding: 'utf8' }));
const j = link(`http://127.0.0.1:${T3_PORT}`); const u = Object.values(j).find(v => typeof v === 'string' && v.includes('/pair'));
console.log('pairing JSON keys:', Object.keys(j).join(','));
const c1 = await browser.newContext(); const p1 = await c1.newPage(); await p1.goto(u); await sleep(3000); console.log('direct:', JSON.stringify(show(await c1.cookies())), redact(p1.url()));
// through the proxy
const c2 = await browser.newContext({ ignoreHTTPSErrors: true }); const p2 = await c2.newPage(); await p2.goto(pairLink()); await sleep(3000); console.log('proxy :', JSON.stringify(show(await c2.cookies())), redact(p2.url()));
// the link used twice
const c3 = await browser.newContext({ ignoreHTTPSErrors: true }); const p3 = await c3.newPage(); const l3 = pairLink(); await p3.goto(l3); await sleep(2500); const c4 = await browser.newContext({ ignoreHTTPSErrors: true }); const p4 = await c4.newPage(); await p4.goto(l3); await sleep(2500);
console.log('second use of one link ->', redact(p4.url()), (await c4.cookies()).length, 'cookies; text:', redact((await p4.innerText('body')).replace(/\s+/g, ' ').slice(0, 120)));
// not paired: what the proxy's visitor sees
const c5 = await browser.newContext({ ignoreHTTPSErrors: true }); const p5 = await c5.newPage(); await p5.goto(`https://desk.tunnels.test:${PUBLIC_PORT}/`); await sleep(2500); console.log('unpaired visitor ->', redact(p5.url()), redact((await p5.innerText('body')).replace(/\s+/g, ' ').slice(0, 120)));
await browser.close(); await edge.stop(); await env.stopAll();
