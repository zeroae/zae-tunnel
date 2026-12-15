import { startT3, pairingUrl, stop, T3, t3Env, scratch } from './lib.mjs';
import { execFileSync } from 'node:child_process';
const p = await startT3();
console.log('isolated; pid', p.pid);
const out = execFileSync(T3, ['auth', 'pairing', 'create', '--help'], { env: t3Env(), encoding: 'utf8' });
console.log(out.slice(0, 1500));
const o2 = execFileSync(T3, ['auth', 'pairing', 'create', '--base-dir', scratch + '/t3home'], { env: t3Env(), encoding: 'utf8' });
console.log(o2.replace(/[A-Za-z0-9_-]{20,}/g, '<redacted>'));
await stop(p);
