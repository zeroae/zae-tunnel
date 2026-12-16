// PROTOTYPE #480: one try each of the store saying awake for a stopped machine, two requests together
// while it sleeps, and a request while it is stopping. node once.mjs <out.json>
import fs from 'node:fs';
import { url, SECRET, CFG, aws, now, sleep, putAwake, sleepMachine, ec2State, load } from './lib.mjs';
import { wakerLines } from './logs.mjs';
const out = {};
const ask = async (t0, path = '/', init = {}) => {
  const s = now();
  try {
    let r = await fetch(url('probe', path), { redirect: 'manual', ...init, headers: { 'x-proto-secret': SECRET, ...init.headers }, signal: AbortSignal.timeout(90000) });
    const first = { status: r.status, at: +(now() - t0).toFixed(2), x: r.headers.get('x-cache') };
    if (r.status !== 307) return { ...first, body: (await r.text()).replace(/\s+/g, ' ').slice(0, 90) };
    const cookie = r.headers.getSetCookie()[0].split(';')[0];
    r = await fetch(url('probe', r.headers.get('location')), { ...init, headers: { 'x-proto-secret': SECRET, cookie, ...init.headers } });
    return { ...first, then: r.status, total: +(now() - t0).toFixed(2), body: (await r.text()).replace(/\s+/g, ' ').slice(0, 60) };
  } catch (e) { return { error: e.cause?.code ?? e.message, after: +(now() - s).toFixed(2) }; }
};
const wakers = async (t0) => { await sleep(12000); return wakerLines(t0 - 1).map((l) => ({ t0: +(l.t0 - t0).toFixed(2), state: l.state, startCalled: !!l.startCall, previous: l.previous, waitedForStop: l.waitedForStop, ok: l.ok, t1: +(l.t1 - t0).toFixed(2) })); };

// 1. stale store: stopped, yet the store says awake
await sleepMachine(); putAwake('1'); await sleep(40000);
let t0 = now();
out.stale = { state: ec2State(), get: await ask(t0), post: await ask(now(), '/form-post', { method: 'POST', body: 'id=stale' }), after: null };
out.stale.after = { state: ec2State() };
console.log(JSON.stringify(out.stale));
// 2. two together
putAwake('0'); await sleep(40000); t0 = now();
const two = await Promise.all([ask(t0), ask(t0, '/form-post', { method: 'POST', body: 'id=two' })]);
out.two = { state: 'stopped', answers: two, wakers: await wakers(t0), load: load() };
console.log(JSON.stringify(out.two));
// 3. while stopping
putAwake('0'); await sleep(40000);
aws('ec2', 'stop-instances', '--instance-ids', CFG.InstanceId);
await sleep(2000); const st = ec2State(); t0 = now();
out.stopping = { state: st, answer: await ask(t0), load: load() };
out.stopping.wakers = await wakers(t0);
console.log(JSON.stringify(out.stopping));
fs.writeFileSync(process.argv[2], JSON.stringify(out, null, 1));
