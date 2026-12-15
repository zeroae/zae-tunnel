// PROTOTYPE #464: wholly new MicroVMs, found by a CloudFront Function through one network call to a resolver Lambda
// (no key-value store). usage: node mvm-res.mjs <n> <out.jsonl> [new|suspended|none-methods]
import { aws, now, sleep, probe, log, endSessions } from "./lib.mjs";
const [nArg, out] = process.argv.slice(2);
const secret = process.env.PROTO_SECRET;
const base = "https://" + process.env.RESDOM;
const ids = () => aws("lambda-microvms", "list-microvms", "--query", "items[?state!='TERMINATED' && state!='TERMINATING'].microvmId", "--output", "text").split(/\s+/).filter(Boolean);
for (let i = 1; i <= Number(nArg); i += 1) {
  for (const id of ids()) { try { aws("lambda-microvms", "terminate-microvm", "--microvm-identifier", id); } catch {} }
  await sleep(4000);
  endSessions(process.env.NODE_ID);
  const t0 = now();
  const result = await probe(base, secret, { gap: 250, limit: 150 });
  const warm = await probe(base, secret, { limit: 5 });
  const rec = { mode: "resolver-new", i, t0, ok: result.ok, nAttempts: result.attempts.length, warm_ms: warm.ok ? (warm.ok.headers_at - warm.ok.sent) * 1000 : null,
    attempts: result.attempts.map((a) => ({ s: +(a.sent - t0).toFixed(3), h: a.headers_at && +(a.headers_at - t0).toFixed(3), st: a.status, e: a.error })) };
  log(out, rec);
  console.log(`resolver new #${i} total=${result.ok ? (result.ok.headers_at - t0).toFixed(2) : "FAILED"}s attempts=${rec.nAttempts}`);
}
