// PROTOTYPE #480: shared by the measuring scripts.
import fs from 'node:fs';
import os from 'node:os';
import crypto from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { chromium } from '../work/node/node_modules/playwright-core/index.mjs';
export const W = new URL('../work/', import.meta.url).pathname;
export const SECRET = fs.readFileSync(W + 'secret', 'utf8').trim();
export const CFG = JSON.parse(fs.readFileSync(W + 'edge.json', 'utf8'));
export const DOMAIN = 'proto480.dev.zeroae.com';
export const url = (n, p = '/') => `https://${n}.${DOMAIN}${p}`;
export const now = () => Date.now() / 1000;
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
export const load = () => +os.loadavg()[0].toFixed(1);
export const aws = (...a) => execFileSync('aws', a, { encoding: 'utf8', timeout: 300000 }).trim();
export const awsJson = (...a) => JSON.parse(aws(...a, '--output', 'json') || 'null');
export const redact = (s) => String(s).replaceAll(SECRET, '<secret>').replace(/(token=|#token=|s=)[^&\s"']+/g, '$1<redacted>');
export const log = (f, o) => fs.appendFileSync(f, redact(JSON.stringify(o)) + '\n');
export const launch = () => chromium.launch({ headless: true, env: { ...process.env, LD_PRELOAD: W + 'nonetlink.so' }, executablePath: process.env.HOME + '/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux-arm64/chrome-headless-shell' });
/** A new browser context that holds the secret's cookie for every name, and no other. */
export async function context(browser, names = ['t3', 'probe', 'app', 't3-2', 't3-3', 't3-4'], opts = {}) {
  const ctx = await browser.newContext({ viewport: { width: 1300, height: 800 }, ...opts });
  await ctx.addCookies(names.map((n) => ({ name: '__Host-proto480', value: SECRET, url: url(n), secure: true, httpOnly: true, sameSite: 'Lax' })));
  return ctx;
}
export const ec2State = () => aws('ec2', 'describe-instances', '--instance-ids', CFG.InstanceId, '--query', 'Reservations[0].Instances[0].State.Name', '--output', 'text');
export function putAwake(v) {
  const etag = awsJson('cloudfront-keyvaluestore', 'describe-key-value-store', '--kvs-arn', CFG.KvsArn).ETag;
  aws('cloudfront-keyvaluestore', 'put-key', '--kvs-arn', CFG.KvsArn, '--key', 'awake', '--value', v, '--if-match', etag);
}
/** What a sleeper would do: say "asleep", wait out the store's lag, stop, and wait until stopped. */
export async function sleepMachine() {
  const t0 = now();
  putAwake('0');
  await sleep(35000);
  if (ec2State() !== 'stopped') {
    aws('ec2', 'stop-instances', '--instance-ids', CFG.InstanceId);
    aws('ec2', 'wait', 'instance-stopped', '--instance-ids', CFG.InstanceId);
  }
  return +(now() - t0).toFixed(1);
}
/** A request from outside the browser, to the machine itself (the awake cookie). */
export const direct = (n, p, init = {}) => fetch(url(n, p), { ...init, headers: { 'x-proto-secret': SECRET, cookie: '__Host-zt-awake=9999999999', ...init.headers }, signal: AbortSignal.timeout(60000) });
export const sha = (s) => crypto.createHash('sha256').update(s).digest('hex');
/** The parts of a wake, in seconds, from the waker's header and the request's start. */
export function parts(w, t0, end) {
  if (!w?.healthy) return null;
  const h = w.health, boot = h.now - h.uptime, listening = boot + h.started;
  const r = (x) => +x.toFixed(2);
  return { noticing: r(w.t0 - t0), ...(w.startCall ? { startCall: r(w.startReturned - w.startCall), ec2: r(boot - w.startReturned), boot: r(listening - boot), firstSession: r(w.healthy - listening), sessionOpen: r(h.openMs / 1000) } : { waited: r(w.healthy - w.t0) }), back: r(end - w.healthy), total: r(end - t0) };
}
