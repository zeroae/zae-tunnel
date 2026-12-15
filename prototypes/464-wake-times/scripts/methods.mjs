// PROTOTYPE #464: what a POST and a WebSocket upgrade get from a sleeping edge, by each way to wake. Throwaway.
// usage: node methods.mjs        (the EC2 machine is put to sleep first, and stopped again between the tests)
import { request } from "node:https";
import { readFileSync } from "node:fs";
import { aws, awsJson, now, sleep, log } from "./lib.mjs";
const cfg = JSON.parse(readFileSync(process.env.CFG, "utf8")).ec2;
const secret = process.env.PROTO_SECRET;
const out = process.env.OUT;
const state = () => aws("ec2", "describe-instances", "--instance-ids", cfg.instanceId, "--query", "Reservations[0].Instances[0].State.Name", "--output", "text");
const putAwake = (v) => {
  const etag = awsJson("cloudfront-keyvaluestore", "describe-key-value-store", "--kvs-arn", cfg.kvsArn).ETag;
  aws("cloudfront-keyvaluestore", "put-key", "--kvs-arn", cfg.kvsArn, "--key", "awake", "--value", v, "--if-match", etag);
};
async function asleep(mode) {
  if (mode === "fn") { putAwake("0"); await sleep(35000); }
  if (state() === "running") aws("ec2", "stop-instances", "--instance-ids", cfg.instanceId);
  while (state() !== "stopped") await sleep(3000);
  await sleep(5000);
}
const call = (host, { method = "GET", path = "/source/16", upgrade = false, body } = {}) =>
  new Promise((resolve) => {
    const t = now();
    const headers = { "x-proto-secret": secret };
    if (upgrade) Object.assign(headers, { connection: "Upgrade", upgrade: "websocket", "sec-websocket-version": "13", "sec-websocket-key": Buffer.from("proto464-key-1234").toString("base64") });
    if (body) headers["content-length"] = String(body.length);
    const req = request({ host, path, method, headers, timeout: 60000 }, (res) => {
      const parts = [];
      res.on("data", (d) => parts.push(d));
      res.on("end", () => resolve({ status: res.statusCode, ms: Math.round((now() - t) * 1000), waker: !!res.headers["x-waker"], body: Buffer.concat(parts).toString().slice(0, 60).replace(/\s+/g, " ") }));
    });
    req.on("upgrade", (res, socket) => { resolve({ status: res.statusCode, upgraded: true, ms: Math.round((now() - t) * 1000) }); socket.destroy(); });
    req.on("error", (e) => resolve({ error: e.message }));
    req.on("timeout", () => { resolve({ error: "timeout" }); req.destroy(); });
    if (body) req.write(body);
    req.end();
  });
for (const [mode, host] of [["og", cfg.domainOg], ["fn", cfg.domainFn]]) {
  for (const [name, opts] of [["POST", { method: "POST", path: "/sink", body: Buffer.from("hello") }], ["WebSocket upgrade", { upgrade: true, path: "/websocket" }], ["GET", {}]]) {
    await asleep(mode);
    const before = state();
    const r = await call(host, opts);
    await sleep(3000);
    const after = state();
    const rec = { way: mode, test: name, instanceBefore: before, instanceThreeSecondsAfter: after, ...r };
    console.log(JSON.stringify(rec)); log(out, rec);
  }
}
