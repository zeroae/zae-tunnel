// PROTOTYPE #479: opening a tab the way a person would, and typing at its terminal.
import fs from 'node:fs';
import { execFileSync } from 'node:child_process';
import { url, docker, sleep } from './browser.mjs';
export const ui = /What should we work on|Set up your agents/i;
export const tabUrl = fs.existsSync('work/tab-url') ? fs.readFileSync('work/tab-url', 'utf8').trim() : url('t3');
export const text = (p) => p.innerText('body').catch(() => '');
export const aws = (...a) => execFileSync('aws', [...a, '--output', 'json'], { encoding: 'utf8' });
export async function open(page) {
  const t0 = Date.now(); let reloads = 0; const navs = [];
  for (;;) {
    const s = await (reloads ? page.reload({ waitUntil: 'load', timeout: 45000 }) : page.goto(tabUrl, { waitUntil: 'load', timeout: 45000 })).then((r) => r?.status()).catch(() => 'error');
    navs.push(s);
    for (let j = 0; j < (s >= 400 ? 0 : 100); j++) { if (ui.test(await text(page))) return { shownMs: Date.now() - t0, reloads, navs }; await sleep(200); }
    if (reloads++ >= 6) return { shownMs: null, reloads: 6, navs };
    await sleep(3000);
  }
}
/** Types a command at the tab's terminal, opening the drawer if need be, and looks for the file it writes. */
export async function terminal(page, mark) {
  try {
    await page.bringToFront();
    const toggle = page.getByRole('button', { name: 'Toggle terminal drawer' });
    const drawn = () => page.locator('canvas').count();
    for (let k = 0; k < 3 && !(await drawn()); k++) {
      if ((await toggle.getAttribute('aria-pressed', { timeout: 3000 })) === 'true') { await toggle.click({ timeout: 3000 }); await sleep(800); }
      await toggle.click({ timeout: 3000 });
      for (let j = 0; j < 30 && !(await drawn()); j++) await sleep(200);
    }
    if (!(await drawn())) return { ok: false, why: 'no terminal drawn', screen: (await text(page)).replace(/\s+/g, ' ').slice(0, 110) };
    await page.locator('canvas').first().click({ timeout: 3000 }); await sleep(800);
    const t0 = Date.now(); await page.keyboard.type(`echo ${mark} > $HOME/m-${mark}\n`, { delay: 15 });
    for (let i = 0; i < 40; i++) { if (docker(`cat $HOME/m-${mark} 2>/dev/null || true`).trim() === mark) return { ok: true, ms: Date.now() - t0 }; await sleep(250); }
    return { ok: false, why: 'no file', screen: (await text(page)).replace(/\s+/g, ' ').slice(0, 110) };
  } catch (e) { return { ok: false, error: e.message.split('\n')[0].slice(0, 100), screen: (await text(page)).replace(/\s+/g, ' ').slice(0, 110) }; }
}
/** The broker's live and ended sessions to this device, by id and start. */
export function sessions() {
  const of = (state) => {
    for (let i = 0; ; i++) {
      try { return JSON.parse(aws('ssm', 'describe-sessions', '--state', state, '--filters', 'key=InvokedAfter,value=2026-12-15T22:00:00Z')).Sessions.filter((s) => /proto-broker/.test(s.Owner)); }
      catch (e) { if (i > 4) throw e; execFileSync('sleep', ['5']); }
    }
  };
  return { active: of('Active').map((s) => [s.SessionId.slice(-8), s.StartDate]), ended: of('History').length };
}
