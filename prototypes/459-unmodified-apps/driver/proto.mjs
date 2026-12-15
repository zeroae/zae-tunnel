import { setup, startA, startB, sleep, launch, url } from './lib.mjs';
const env = await setup({ t3: false });
for (const [k, f] of [['A', startA], ['B', startB]]) {
  const e = f({}, env.ends); await sleep(2000);
  const b = await launch(); const c = await b.newContext({ ignoreHTTPSErrors: true }); const p = await c.newPage(); await p.goto(url('probe'));
  console.log(k, await p.evaluate(() => performance.getEntriesByType('navigation')[0].nextHopProtocol));
  await b.close(); await e.stop();
}
await env.stopAll();
