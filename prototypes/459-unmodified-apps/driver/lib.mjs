// PROTOTYPE (#459): starts and stops what an experiment needs, by process ids it started itself.
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright-core';

export const here = path.dirname(fileURLToPath(import.meta.url));
export const root = path.resolve(here, '..');
export const work = path.join(root, 'work');
export const scratch = fs.readFileSync(path.join(work, 'scratch.path'), 'utf8').trim();
export const bin = (n) => path.join(root, 'harness/target/release', n);
export const caddyBin = path.join(root, 'tools/caddy/caddy');
export const PUBLIC_PORT = 8443;
export const T3_PORT = 3995, PROBE_PORT = 3996;
export const LISTEN = { http: 19001, probe: 19002, t3: 19003 };
export const HOSTS = { app: 'app.tunnels.test', probe: 'probe.tunnels.test', desk: 'desk.tunnels.test' };
export const sleep = (ms) => new Promise(r => setTimeout(r, ms));
const started = new Set();
export function start(cmd, args, { env, name, quiet } = {}) {
  const log = fs.openSync(path.join(work, `${name ?? path.basename(cmd)}.log`), 'w');
  const p = spawn(cmd, args, { stdio: ['pipe', log, log], env: env ?? process.env, detached: false });
  started.add(p); p.on('exit', () => started.delete(p)); p.name = name; return p;
}
export function stop(p, sig = 'SIGTERM') { if (p && p.exitCode === null) { p.kill(sig); } return new Promise(r => p?.exitCode === null ? p.once('exit', r) : r()); }
process.on('exit', () => { for (const p of started) { try { p.kill('SIGKILL'); } catch {} } });
for (const s of ['SIGINT', 'SIGTERM']) process.on(s, () => process.exit(1));

export function t3Env() { // a minimal environment: nothing of the owner's instance reaches the second one
  const home = path.join(scratch, 't3home');
  return { PATH: '/usr/bin:/bin', HOME: home, T3CODE_HOME: home };
}
export const T3 = `${process.env.HOME}/.t3/runtime/versions/0.1.16/t3`;
export async function startT3() {
  const home = path.join(scratch, 't3home');
  const p = spawn(T3, ['serve', '--port', String(T3_PORT), '--host', '127.0.0.1', '--base-dir', home, '--no-browser', path.join(scratch, 't3cwd')],
    { env: t3Env(), stdio: ['ignore', fs.openSync(path.join(scratch, 't3.log'), 'a'), fs.openSync(path.join(scratch, 't3.log'), 'a')] });
  started.add(p); p.name = 't3';
  for (let i = 0; i < 60; i++) { try { await fetch(`http://127.0.0.1:${T3_PORT}/`); break; } catch { await sleep(500); } }
  // isolation check: environment and every file it holds open
  const env = fs.readFileSync(`/proc/${p.pid}/environ`, 'utf8').split('\0');
  if (!env.includes(`T3CODE_HOME=${home}`) || !env.includes(`HOME=${home}`)) throw new Error('t3 is not isolated: environment');
  for (const fd of fs.readdirSync(`/proc/${p.pid}/fd`)) {
    let l; try { l = fs.readlinkSync(`/proc/${p.pid}/fd/${fd}`); } catch { continue; }
    if (l.startsWith('/') && l.includes('/.t3/') && !l.includes('/.t3/runtime/versions/')) throw new Error('t3 holds ' + l);
  }
  return p;
}
export async function pairingUrl() { // a fresh one-time link, read from this instance's own CLI; never written anywhere
  const out = execFileSync(T3, ['auth', 'pairing', 'create', '--base-dir', path.join(scratch, 't3home')], { env: t3Env(), encoding: 'utf8' });
  return out;
}

// --- the two ways of building the proxy
export function caddyfile({ rewrite, hostonly, mode503, own }) {
  const site = (h, port) => {
    const up = `127.0.0.1:${port}`; const mine = own?.[h];
    if (!rewrite && !hostonly) return `  @${h} host ${HOSTS[h]}\n  handle @${h} {\n    reverse_proxy ${up}\n  }\n`;
    if (hostonly) return `  @${h} host ${HOSTS[h]}\n  handle @${h} {\n    reverse_proxy ${up} {\n      header_up Host ${mine}\n    }\n  }\n`;
    return `  @${h} host ${HOSTS[h]}\n  handle @${h} {\n    @o header Origin *\n    reverse_proxy @o ${up} {\n      header_up Host ${mine}\n      header_up Origin http://${mine}\n    }\n    reverse_proxy ${up} {\n      header_up Host ${mine}\n    }\n  }\n`;
  };
  const body = mode503 ? `  header Retry-After 5\n  respond "the edge is asleep" 503\n`
    : site('app', LISTEN.http) + site('probe', LISTEN.probe) + site('desk', LISTEN.t3) + `  respond 404\n`;
  return `{\n  admin off\n  auto_https off\n  persist_config off\n  log {\n    output discard\n  }\n}\n:${PUBLIC_PORT} {\n  tls ${work}/cert.pem ${work}/key.pem\n${body}}\n`;
}
export const ownOf = (ends) => ({ app: ends.app, probe: `127.0.0.1:${PROBE_PORT}`, desk: `127.0.0.1:${T3_PORT}` });
export function startA(opts, ends) {
  const procs = [];
  const conf = path.join(work, 'Caddyfile'); fs.writeFileSync(conf, caddyfile({ ...opts, own: ownOf(ends) }));
  const listen = start(bin('listen'), [ends.broker, ends.token, ...Object.entries(LISTEN).map(([s, p]) => `${s}=${p}`)], { name: 'listen' });
  const caddy = start(caddyBin, ['run', '--config', conf, '--adapter', 'caddyfile'], { name: 'caddy' });
  return { kind: 'A', procs: { listen, caddy }, stop: async (sig = 'SIGTERM') => { await stop(caddy, sig); await stop(listen, sig); } };
}
export function startB(opts, ends) {
  const args = [ends.broker, ends.token, String(PUBLIC_PORT), path.join(work, 'cert.pem'), path.join(work, 'key.pem')];
  if (opts.rewrite) args.push('--rewrite');
  if (opts.hostonly) args.push('--rewrite-host');
  for (const [k, h] of Object.entries(HOSTS)) args.push(`${h}=${{ app: 'http', probe: 'probe', desk: 't3' }[k]}@${{ app: ends.app.split(':')[1], probe: PROBE_PORT, desk: T3_PORT }[k]}`);
  const edge = start(bin('edge'), args, { name: 'edge' });
  return { kind: 'B', procs: { edge }, stop: async (sig = 'SIGTERM') => { await stop(edge, sig); } };
}
export function start503() {
  const conf = path.join(work, 'Caddyfile503'); fs.writeFileSync(conf, caddyfile({ mode503: true }));
  const caddy = start(caddyBin, ['run', '--config', conf, '--adapter', 'caddyfile'], { name: 'caddy503' });
  return { stop: () => stop(caddy) };
}

export const TAP_PORT = 3997;
export async function startEnds(tap) {
  const p = start(bin('ends'), ['--probe-port', String(PROBE_PORT), '--t3-port', String(tap ? TAP_PORT : T3_PORT)], { name: 'ends' });
  // its first line of output is JSON; read from its log
  const logf = path.join(work, 'ends.log');
  for (let i = 0; i < 100; i++) {
    const t = fs.existsSync(logf) ? fs.readFileSync(logf, 'utf8').trim().split('\n').filter(l => l.startsWith('{')).pop() : null;
    if (t) return { ...JSON.parse(t), proc: p };
    await sleep(200);
  }
  throw new Error('ends did not start');
}
export async function launch(headless = true) {
  return chromium.launch({ headless, args: [`--host-resolver-rules=MAP *.tunnels.test 127.0.0.1`], ignoreDefaultArgs: [] });
}
export const url = (h, p = '/') => `https://${HOSTS[h]}:${PUBLIC_PORT}${p}`;
export async function waitUp(h = 'probe', ms = 30000) {
  const t = Date.now();
  while (Date.now() - t < ms) {
    try { const r = await fetch(`https://127.0.0.1:${PUBLIC_PORT}/`, { headers: { host: HOSTS[h] }, dispatcher: undefined }); return r.status; } catch { await sleep(300); }
  }
  throw new Error('proxy not up');
}

export async function setup({ t3 = true, tap = false } = {}) {
  const tapp = tap ? start('node', [path.join(here, 'tap.mjs'), String(TAP_PORT), String(T3_PORT), path.join(work, 'tap.jsonl')], { name: 'tap' }) : null;
  const probe = start('node', [path.join(here, 'probe.mjs'), String(PROBE_PORT)], { name: 'probe' });
  const t3p = t3 ? await startT3() : null;
  const ends = await startEnds(tap);
  return { probe, t3: t3p, ends, stopAll: async () => { await stop(ends.proc); await stop(probe); if (t3p) await stop(t3p); if (tapp) await stop(tapp); } };
}

export function pairLink() { // a one-time link at the public name; held in memory only
  const out = execFileSync(T3, ['auth', 'pairing', 'create', '--base-dir', path.join(scratch, 't3home'), '--base-url', `https://${HOSTS.desk}:${PUBLIC_PORT}`, '--label', 'proto459', '--ttl', '30m', '--json'], { env: t3Env(), encoding: 'utf8' });
  const j = JSON.parse(out); return j.pairUrl ?? j.url ?? j.link ?? j.pairingUrl ?? Object.values(j).find(v => typeof v === 'string' && v.includes('/pair'));
}
export const redact = (s) => String(s).replace(/(token=)[^&\s"']+/g, '$1<redacted>').replace(/[A-Za-z0-9_-]{24,}/g, '<redacted>');
