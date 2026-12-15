// PROTOTYPE #464: how soon a CloudFront Function sees a change of a key-value store record. Throwaway.
// usage: node propagation.mjs <kvsArn> <https url of /__edge> <rounds> <out.jsonl>
// It flips `awake` between 0 and 1, and polls the url every 200 ms until the answer changes (the waker's 503 or the edge's 200).
import { aws, awsJson, now, sleep, log } from "./lib.mjs";
const [kvsArn, url, rounds, out] = process.argv.slice(2);
const secret = process.env.PROTO_SECRET;
const get = async () => {
  try {
    const r = await fetch(url, { headers: { "x-proto-secret": secret }, signal: AbortSignal.timeout(20000) });
    await r.arrayBuffer();
    return r.headers.get("x-waker") ? "waker" : r.status === 200 ? "edge" : `other${r.status}`;
  } catch (e) { return "err"; }
};
let v = (await get()) === "edge" ? 1 : 0;
for (let i = 1; i <= Number(rounds); i += 1) {
  const want = v === 1 ? "waker" : "edge";
  const nv = 1 - v;
  const etag = awsJson("cloudfront-keyvaluestore", "describe-key-value-store", "--kvs-arn", kvsArn).ETag;
  const t0 = now();
  aws("cloudfront-keyvaluestore", "put-key", "--kvs-arn", kvsArn, "--key", "awake", "--value", String(nv), "--if-match", etag);
  const tPut = now();
  let seen = null, polls = 0;
  while (now() - tPut < 400) {
    polls += 1;
    if ((await get()) === want) { seen = now(); break; }
    await sleep(200);
  }
  const rec = { i, to: nv, put_s: tPut - t0, seen_after_put_s: seen && seen - tPut, polls };
  log(out, rec);
  console.log(JSON.stringify(rec));
  v = nv;
}
