// PROTOTYPE (#473): a TLS terminator in front of the plain-HTTP edge (as CloudFront stands in the design), and Chromium.
import fs from 'node:fs';
import net from 'node:net';
import tls from 'node:tls';
import os from 'node:os';
import path from 'node:path';
import { execFileSync, spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
import { work, PORTS, HOSTS, sleep } from './lib.mjs';

export function tlsTerm(toPort) {
  const server = tls.createServer({ key: fs.readFileSync(path.join(work, 'key.pem')), cert: fs.readFileSync(path.join(work, 'cert.pem')) }, (sock) => {
    const up = net.connect(toPort, '127.0.0.1');
    sock.pipe(up); up.pipe(sock);
    for (const x of [sock, up]) x.on('error', () => { sock.destroy(); up.destroy(); });
    sock.on('close', () => up.destroy()); up.on('close', () => sock.destroy());
  });
  return new Promise((r) => server.listen(PORTS.tls, '127.0.0.1', () => r(server)));
}
export const launch = () => chromium.launch({ headless: true, args: ['--host-resolver-rules=MAP *.tunnels.test 127.0.0.1'] });
export const url = (h, p = '/') => `https://${HOSTS[h]}:${PORTS.tls}${p}`;
/** Opens a page of a name; where the edge sends the browser to the sign-in host, signs in with the fake form. */
export async function visit(page, h, p = '/') {
  await page.goto(url(h, p));
  if (new URL(page.url()).hostname === HOSTS.signin) {
    await Promise.all([page.waitForURL((u) => u.hostname === HOSTS[h]), page.click('button')]);
  }
}

// T3 Code, the owner's installed binary, as a second instance in a temporary folder (as the 459 driver does)
export const T3 = `${process.env.HOME}/.t3/runtime/versions/0.1.16/t3`;
export function t3Env(home) { return { PATH: '/usr/bin:/bin', HOME: home, T3CODE_HOME: home }; }
export async function startT3(scratch) {
  const home = path.join(scratch, 't3home'); fs.mkdirSync(path.join(scratch, 't3cwd'), { recursive: true });
  const log = fs.openSync(path.join(scratch, 't3.log'), 'a');
  const p = spawn(T3, ['serve', '--port', String(PORTS.t3), '--host', '127.0.0.1', '--base-dir', home, '--no-browser', path.join(scratch, 't3cwd')], { env: t3Env(home), stdio: ['ignore', log, log] });
  for (let i = 0; i < 90; i++) { try { if ((await fetch(`http://127.0.0.1:${PORTS.t3}/`)).status === 200) break; } catch {} await sleep(500); } // ready: it answers 503 while it starts
  const env = fs.readFileSync(`/proc/${p.pid}/environ`, 'utf8').split('\0');
  if (!env.includes(`T3CODE_HOME=${home}`) || !env.includes(`HOME=${home}`)) throw new Error('t3 is not isolated: environment');
  for (const fd of fs.readdirSync(`/proc/${p.pid}/fd`)) {
    let l; try { l = fs.readlinkSync(`/proc/${p.pid}/fd/${fd}`); } catch { continue; }
    if (l.startsWith('/') && l.includes('/.t3/') && !l.includes('/.t3/runtime/versions/')) throw new Error('t3 holds ' + l);
  }
  p.home = home; return p;
}
export function pairLink(home) { // held in memory, never written
  const out = execFileSync(T3, ['auth', 'pairing', 'create', '--base-dir', home, '--base-url', `https://${HOSTS.desk}:${PORTS.tls}`, '--label', 'proto473', '--ttl', '30m', '--json'], { env: t3Env(home), encoding: 'utf8' });
  const j = JSON.parse(out); return j.pairUrl ?? j.url ?? j.link ?? j.pairingUrl ?? Object.values(j).find((v) => typeof v === 'string' && v.includes('/pair'));
}
export const redact = (s) => String(s).replace(/(token=)[^&\s"']+/g, '$1<redacted>').replace(/[A-Za-z0-9_-]{24,}/g, '<redacted>');
export const scratch = () => fs.mkdtempSync(path.join(os.tmpdir(), 'proto473-'));
