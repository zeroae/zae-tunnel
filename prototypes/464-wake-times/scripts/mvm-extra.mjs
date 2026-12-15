// PROTOTYPE #464: the rate a MicroVM carries, and whether a quiet open WebSocket lets it suspend. Throwaway.
// usage: node mvm-extra.mjs rate | idle
import { readFileSync } from "node:fs";
import { aws, awsJson, now, sleep, log } from "./lib.mjs";
const cfg = JSON.parse(readFileSync(process.env.CFG, "utf8")).microvm;
const secret = process.env.PROTO_SECRET;
const base = "https://" + cfg.domain;
const out = process.env.OUT;
const putKey = (key, value) => {
  const etag = awsJson("cloudfront-keyvaluestore", "describe-key-value-store", "--kvs-arn", cfg.kvsArn).ETag;
  aws("cloudfront-keyvaluestore", "put-key", "--kvs-arn", cfg.kvsArn, "--key", key, "--value", value, "--if-match", etag);
};
const state = (id) => aws("lambda-microvms", "get-microvm", "--microvm-identifier", id, "--query", "state", "--output", "text");

if (process.argv[2] === "rate") {
  for (const bytes of [2_000_000, 10_000_000, 30_000_000]) {
    const t = now();
    const r = await fetch(`${base}/source/${bytes}`, { headers: { "x-proto-secret": secret } });
    let got = 0, first = null;
    for await (const c of r.body) { if (first === null) first = now() - t; got += c.length; }
    const dt = now() - t;
    const rec = { test: "download", bytes, got, seconds: dt, first_byte_s: first, MBps: got / dt / 1e6 };
    console.log(JSON.stringify(rec)); log(out, rec);
  }
  for (const bytes of [2_000_000, 10_000_000]) {
    const body = Buffer.alloc(bytes, 7);
    const t = now();
    const r = await fetch(`${base}/sink`, { method: "POST", body, headers: { "x-proto-secret": secret, "content-type": "application/octet-stream" }, duplex: "half" });
    const text = (await r.text()).slice(0, 20);
    const dt = now() - t;
    const rec = { test: "upload", bytes, status: r.status, seconds: dt, MBps: bytes / dt / 1e6, answer: text };
    console.log(JSON.stringify(rec)); log(out, rec);
  }
} else {
  // A MicroVM that suspends after 60 s without traffic.
  const IMG = process.env.IMG;
  const conn = ["--ingress-network-connectors", "arn:aws:lambda:us-east-1:aws:network-connector:aws-network-connector:HTTP_INGRESS", "--egress-network-connectors", "arn:aws:lambda:us-east-1:aws:network-connector:aws-network-connector:INTERNET_EGRESS"];
  const run = JSON.parse(aws("lambda-microvms", "run-microvm", "--image-identifier", IMG, ...conn, "--idle-policy", '{"autoResumeEnabled":true,"maxIdleDurationSeconds":60,"suspendedDurationSeconds":3000}', "--maximum-duration-in-seconds", "7200", "--output", "json"));
  const id = run.microvmId;
  console.log("run", id);
  const t0 = now();
  while (state(id) !== "RUNNING") await sleep(500);
  const tok = aws("lambda-microvms", "create-microvm-auth-token", "--microvm-identifier", id, "--expiration-in-minutes", "60", "--allowed-ports", '[{"allPorts":{}}]', "--query", 'authToken."X-aws-proxy-auth"', "--output", "text");
  putKey("endpoint", run.endpoint); putKey("token", tok);
  // Wait until the function sends visitors to this one.
  let seen = null;
  for (let i = 0; i < 400 && !seen; i += 1) {
    const r = await fetch(`${base}/source/16`, { headers: { "x-proto-secret": secret } }).catch(() => null);
    if (r && r.status === 200) { await r.arrayBuffer(); seen = now(); } else await sleep(1000);
  }
  console.log(`visible through CloudFront after ${(seen - t0).toFixed(0)} s`);
  const events = [];
  const ev = (s) => { const line = `+${(now() - t0).toFixed(0)}s ${s}`; console.log(line); events.push(line); log(out, { t: now(), s }); };
  const poll = async (secs, label) => { const end = now() + secs; let last = ""; while (now() < end) { const s = state(id); if (s !== last) { ev(`${label}: microvm ${s}`); last = s; } await sleep(5000); } return last; };
  // 1. A WebSocket, open and quiet, for 5 minutes (idle policy: 60 s).
  const url = base.replace("https", "wss") + "/websocket";
  let closed = null;
  const ws = new WebSocket(url, { headers: { "x-proto-secret": secret } });
  ws.addEventListener("open", () => ev("quiet websocket open"));
  ws.addEventListener("close", (c) => { closed = c.code; ev(`quiet websocket CLOSED ${c.code}`); });
  await sleep(1000);
  const s1 = await poll(300, "quiet websocket");
  if (!closed) { ws.send("hello after 5 minutes"); await sleep(2000); ev(`state after a message on the quiet websocket: ${state(id)}`); }
  ws.close();
  // 2. Closed: how long until it suspends.
  const tClose = now();
  while (state(id) === "RUNNING" && now() - tClose < 400) await sleep(2000);
  ev(`after closing the websocket it suspended in ${(now() - tClose).toFixed(0)} s (state ${state(id)})`);
  // 3. x.
  const ws2 = new WebSocket(url, { headers: { "x-proto-secret": secret } });
  ws2.addEventListener("open", () => ev("pinging websocket open (the microvm resumed for it if it was suspended)"));
  await sleep(2000);
  const tEnd = now() + 300; let last = "";
  while (now() < tEnd) { for (let k = 0; k < 3; k += 1) { if (ws2.readyState === 1) ws2.send("0123456789abcdefg"); await sleep(10000); } const s = state(id); if (s !== last) { ev(`pinging websocket (17 bytes each 10 s): microvm ${s}`); last = s; } }
  ws2.close();
  aws("lambda-microvms", "terminate-microvm", "--microvm-identifier", id);
  console.log("terminated", id);
}
