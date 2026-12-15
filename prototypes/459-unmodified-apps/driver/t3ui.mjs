import { setup, startB, sleep, launch, url, pairLink, redact, work } from './lib.mjs';
const env = await setup({ t3: true }); const edge = startB({}, env.ends); await sleep(2000);
const browser = await launch(); const ctx = await browser.newContext({ ignoreHTTPSErrors: true, viewport: { width: 1300, height: 800 } }); const page = await ctx.newPage();
const socks = []; page.on('websocket', w => socks.push(w));
await page.goto(pairLink()); await sleep(4000);
await page.getByText('Start without an agent').first().click(); await sleep(1500);
await page.getByRole('button', { name: 'Start' }).last().click(); await sleep(3000);
await page.mouse.click(1241, 26); await sleep(3000); // the second icon
await page.screenshot({ path: work + '/ui2.png' });
console.log((await page.getByRole('button').allInnerTexts()).filter(Boolean).join(' | '));
console.log(redact(await page.innerText('body')).slice(0, 500));
await browser.close(); await edge.stop(); await env.stopAll();
