// PROTOTYPE #479: what the terminal is made of, so that the check can wait for it.
import { launch, context, watch, sleep } from './browser.mjs';
import { open } from './common.mjs';
const b = await launch(); const ctx = await context(b, { storageState: 'work/state.json' }); const p = await ctx.newPage(); watch(p);
console.log(JSON.stringify(await open(p)));
const probe = () => p.evaluate(() => ({ canvas: document.querySelectorAll('canvas').length, xterm: document.querySelectorAll('.xterm').length, buttons: [...document.querySelectorAll('button[aria-label]')].map((b) => b.getAttribute('aria-label')).filter((l) => /termin|panel|bottom/i.test(l)), hints: [...document.querySelectorAll('[class*=term],[data-testid*=term],textarea')].slice(0, 6).map((e) => e.tagName + '.' + String(e.className).slice(0, 50) + ' ' + (e.getAttribute('aria-label') ?? '')) }));
console.log(JSON.stringify(await probe()));
await p.screenshot({ path: 'work/x0.png' });
const w2 = []; p.on('response', (r) => w2.push(r.status() + ' ' + new URL(r.url()).pathname.slice(0, 60))); p.on('console', (m) => m.type() === 'error' && console.log('console', m.text().slice(0, 200)));
const t = p.getByRole('button', { name: 'Toggle terminal drawer' });
for (let i = 0; i < 2; i++) {
  console.log('pressed', await t.getAttribute('aria-pressed'), await t.getAttribute('data-pressed'));
  await t.click(); await sleep(6000);
  console.log('after', await t.getAttribute('aria-pressed'), await p.locator('canvas').count(), await p.locator('textarea').count(), JSON.stringify(await p.evaluate(() => [...document.querySelectorAll('*')].filter((e) => e.shadowRoot).map((e) => e.tagName))));
  await p.screenshot({ path: `work/x${i + 1}.png` });
}
console.log(w2.join('\n'));
await b.close();
