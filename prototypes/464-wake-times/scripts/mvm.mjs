// PROTOTYPE #464: wakes of a Lambda MicroVM behind CloudFront. Throwaway.
// usage: node mvm.mjs resume|new <n> <out.jsonl>
//   resume: suspend-microvm, then a request through CloudFront finds it suspended; Lambda holds the request
//   new:    terminate, run-microvm, write endpoint and token to the key-value store, then the first request
import { readFileSync } from "node:fs";
import { aws, awsJson, now, sleep, probe, log, endSessions } from "./lib.mjs";

const [mode, nArg, out] = process.argv.slice(2);
const n = Number(nArg);
const cfg = JSON.parse(readFileSync(process.env.CFG, "utf8")).microvm;
const secret = process.env.PROTO_SECRET;
const base = "https://" + cfg.domain;
const IMG = process.env.IMG;
const ports = '[{"allPorts":{}}]';
const idle = '{"autoResumeEnabled":true,"maxIdleDurationSeconds":3000,"suspendedDurationSeconds":28000}';
const conn = ["--ingress-network-connectors", "arn:aws:lambda:us-east-1:aws:network-connector:aws-network-connector:HTTP_INGRESS", "--egress-network-connectors", "arn:aws:lambda:us-east-1:aws:network-connector:aws-network-connector:INTERNET_EGRESS"];
const putKey = (key, value) => {
  const etag = awsJson("cloudfront-keyvaluestore", "describe-key-value-store", "--kvs-arn", cfg.kvsArn).ETag;
  aws("cloudfront-keyvaluestore", "put-key", "--kvs-arn", cfg.kvsArn, "--key", key, "--value", value, "--if-match", etag);
};
const state = (id) => aws("lambda-microvms", "get-microvm", "--microvm-identifier", id, "--query", "state", "--output", "text");
const token = (id) => aws("lambda-microvms", "create-microvm-auth-token", "--microvm-identifier", id, "--expiration-in-minutes", "60", "--allowed-ports", ports, "--query", 'authToken."X-aws-proxy-auth"', "--output", "text");
async function until(id, want, limit = 120) {
  const t = now();
  while (now() - t < limit) {
    if (state(id) === want) return now() - t;
    await sleep(250);
  }
  throw new Error(`never ${want}`);
}

let id = process.env.MVM_ID || null;
for (let i = 1; i <= n; i += 1) {
  const rec = { mode, i };
  if (mode === "new") {
    if (id) { try { aws("lambda-microvms", "terminate-microvm", "--microvm-identifier", id); } catch {} await sleep(3000); }
    endSessions(process.env.NODE_ID);
    const t0 = now();
    rec.t0 = t0;
    const run = JSON.parse(aws("lambda-microvms", "run-microvm", "--image-identifier", IMG, ...conn, "--idle-policy", idle, "--maximum-duration-in-seconds", "28800", "--output", "json"));
    rec.runCall = now() - t0;
    id = run.microvmId;
    rec.toRunning = await until(id, "RUNNING");
    const tTok = now();
    const tok = token(id);
    rec.tokenCall = now() - tTok;
    const tK = now();
    putKey("endpoint", run.endpoint);
    putKey("token", tok);
    rec.kvsWrite = now() - tK;
    rec.kvsDone = now() - t0;
  } else {
    // Put it to sleep, wait until it is, and begin.
    const st = state(id);
    if (st === "RUNNING") aws("lambda-microvms", "suspend-microvm", "--microvm-identifier", id);
    const ts = now();
    await until(id, "SUSPENDED", 120);
    rec.suspendTook = now() - ts;
    if (i > 5) await sleep(40000);
    if ((i - 1) % 8 === 0) { putKey("token", token(id)); await sleep(1000); }
    rec.t0 = now();
  }
  const result = await probe(base, secret, { gap: 250, limit: 200 });
  const warm = await probe(base, secret, { limit: 5 });
  rec.ok = result.ok;
  rec.nAttempts = result.attempts.length;
  rec.warm_ms = warm.ok ? (warm.ok.headers_at - warm.ok.sent) * 1000 : null;
  rec.attempts = result.attempts.map((a) => ({ s: +(a.sent - rec.t0).toFixed(3), h: a.headers_at && +(a.headers_at - rec.t0).toFixed(3), st: a.status, e: a.error }));
  rec.id = id;
  rec.quick = i <= 5;
  log(out, rec);
  console.log(`mvm/${mode} #${i} total=${result.ok ? (result.ok.headers_at - rec.t0).toFixed(2) : "FAILED"}s attempts=${rec.nAttempts} ${JSON.stringify({ run: rec.runCall, running: rec.toRunning, kvs: rec.kvsWrite, suspend: rec.suspendTook })}`);
}
console.log("microvm id", id);
