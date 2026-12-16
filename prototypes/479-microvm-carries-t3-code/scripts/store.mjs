// PROTOTYPE #479: the remembered address. node store.mjs <out.json> time|missing|terminated <microvm-id>
//   time        1 request a second, with the record and with the store skipped (x-proto-nostore), alternating
//   missing     delete the record, then 1 request a second: how long the store stays behind
//   terminated  terminate the MicroVM under a good record; what a visitor gets; then let good-until pass
import fs from 'node:fs';
import { execFileSync } from 'node:child_process';
import { url, SECRET, sleep, redact } from './browser.mjs';
const [out, mode, id] = process.argv.slice(2);
const kvsArn = Object.values(JSON.parse(fs.readFileSync('work/front.json', 'utf8')))[0].KvsArn;
const aws = (...a) => execFileSync('aws', [...a, '--output', 'json'], { encoding: 'utf8' });
const etag = () => JSON.parse(aws('cloudfront-keyvaluestore', 'describe-key-value-store', '--kvs-arn', kvsArn)).ETag;
const record = () => { try { return JSON.parse(aws('cloudfront-keyvaluestore', 'get-key', '--kvs-arn', kvsArn, '--key', 'mvm')).Value; } catch { return null; } };
const t0 = Date.now(); const at = () => +((Date.now() - t0) / 1000).toFixed(1);
async function ask(extra = {}) {
  const t = performance.now();
  try {
    const r = await fetch(url('probe', '/'), { headers: { 'x-proto-secret': SECRET, ...extra }, signal: AbortSignal.timeout(70000) });
    const body = await r.text();
    return { at: at(), status: r.status, ms: Math.round(performance.now() - t), how: r.headers.get('x-proto-how'), xcache: r.headers.get('x-cache'), body: r.status === 200 ? undefined : redact(body).replace(/\s+/g, ' ').slice(0, 80) };
  } catch (e) { return { at: at(), status: 'ERR', ms: Math.round(performance.now() - t), body: e.message }; }
}
const pct = (a, p) => { const s = [...a].sort((x, y) => x - y); return s[Math.min(s.length - 1, Math.floor((p / 100) * s.length))]; };
const r = { mode, rows: [] };
if (mode === 'time') {
  await ask(); // one, to open the connection
  for (let i = 0; i < 80; i++) { await sleep(700); r.rows.push({ skip: i % 2 === 1, ...(await ask(i % 2 === 1 ? { 'x-proto-nostore': '1' } : {})) }); }
  for (const [name, skip] of [['store', false], ['resolver', true]]) {
    const ok = r.rows.filter((x) => x.skip === skip && x.status === 200 && x.how === name).map((x) => x.ms);
    r[name] = { n: ok.length, p50: pct(ok, 50), p90: pct(ok, 90), max: pct(ok, 100) };
  }
  r.others = r.rows.filter((x) => x.status !== 200).map((x) => x.status);
  console.log(JSON.stringify({ store: r.store, resolver: r.resolver, others: r.others }));
} else {
  if (mode === 'missing') aws('cloudfront-keyvaluestore', 'delete-key', '--kvs-arn', kvsArn, '--key', 'mvm', '--if-match', etag());
  else { r.recordGoodForS = Math.round(Number(record().split('|')[0]) - Date.now() / 1000); aws('lambda-microvms', 'terminate-microvm', '--microvm-identifier', id); }
  const until = mode === 'missing' ? 75 : 90;
  while (at() < until) { r.rows.push(await ask()); await sleep(1000); }
  if (mode === 'terminated') {
    // good-until is up to 55 minutes off. Rewrite it to 20 s from now: what follows is what happens when it passes.
    const v = record().split('|'); v[0] = String(Math.round(Date.now() / 1000) + 20);
    aws('cloudfront-keyvaluestore', 'put-key', '--kvs-arn', kvsArn, '--key', 'mvm', '--value', v.join('|'), '--if-match', etag());
    r.goodUntilSetAt = at();
    let ok = 0; while (at() < 240 && ok < 45) { const q = await ask(); r.rows.push(q); if (q.status === 200) ok++; await sleep(1000); }
  }
  let last = ''; r.changes = r.rows.filter((q) => { const k = `${q.status}|${q.how}|${q.body}`; const c = k !== last; last = k; return c; });
  console.log(JSON.stringify({ recordGoodForS: r.recordGoodForS, goodUntilSetAt: r.goodUntilSetAt, changes: r.changes.map((q) => `${q.at}s ${q.status} ${q.how} ${q.ms}ms ${q.body ?? ''}`) }, null, 1));
}
fs.writeFileSync(out, JSON.stringify(r, null, 1));
