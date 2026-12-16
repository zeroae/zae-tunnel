// PROTOTYPE #479: one request every 2 s, straight at the endpoint, with nothing else going on.
import fs from 'node:fs';
import { get, sleep, summary } from './lib.mjs';
const r = []; for (let i = 0; i < 45; i++) { r.push(await get('/__stats')); await sleep(2000); }
const out = { ...summary(r), order: r.map((x) => (x.status === 200 ? '.' : 'x')).join('') };
fs.writeFileSync(process.argv[2], JSON.stringify(out, null, 1)); console.log(out.order, JSON.stringify(out.by));
process.exit(0);
