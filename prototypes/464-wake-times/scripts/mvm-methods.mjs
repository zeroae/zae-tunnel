// PROTOTYPE #464: a POST and a WebSocket upgrade as the request that finds the MicroVM suspended, and as the one that
// finds none (resolver distribution). Each is retried every 250 ms until it is answered by the app. Throwaway.
import { request } from "node:https";
import { aws, now, sleep, log, endSessions } from "./lib.mjs";
const secret = process.env.PROTO_SECRET, host = process.env.RESDOM, out = process.env.OUT;
const ids = () => aws("lambda-microvms", "list-microvms", "--query", "items[?state!='TERMINATED' && state!='TERMINATING'].[microvmId,state]", "--output", "text").split("\n").filter(Boolean).map((l) => l.split(/\s+/));
const call = ({ method = "GET", path, upgrade = false, body }) => new Promise((resolve) => {
  const t = now();
  const headers = { "x-proto-secret": secret };
  if (upgrade) Object.assign(headers, { connection: "Upgrade", upgrade: "websocket", "sec-websocket-version": "13", "sec-websocket-key": Buffer.from("proto464-key-1234").toString("base64") });
  if (body) headers["content-length"] = String(body.length);
  const req = request({ host, path, method, headers, timeout: 60000 }, (res) => {
    const parts = []; res.on("data", (d) => parts.push(d));
    res.on("end", () => resolve({ status: res.statusCode, ms: Math.round((now() - t) * 1000), body: Buffer.concat(parts).toString().slice(0, 50).replace(/\s+/g, " ") }));
  });
  req.on("upgrade", (res, socket) => { resolve({ status: res.statusCode, upgraded: true, ms: Math.round((now() - t) * 1000) }); socket.destroy(); });
  req.on("error", (e) => resolve({ error: e.message })); req.on("timeout", () => { resolve({ error: "timeout" }); req.destroy(); });
  if (body) req.write(body); req.end();
});
async function prepare(find) {
  for (const [id, st] of ids()) { try { find === "none" ? aws("lambda-microvms", "terminate-microvm", "--microvm-identifier", id) : (st === "RUNNING" && aws("lambda-microvms", "suspend-microvm", "--microvm-identifier", id)); } catch {} }
  await sleep(5000);
  endSessions(process.env.NODE_ID);
  if (find === "suspended") {
    if (!ids().length) { await call({ path: "/source/16" }); for (let k = 0; k < 60 && !ids().some(([, s]) => s === "RUNNING"); k += 1) await sleep(1000); await call({ path: "/source/16" }); for (const [id] of ids()) aws("lambda-microvms", "suspend-microvm", "--microvm-identifier", id); await sleep(5000); }
  }
}
for (const find of ["suspended", "none"]) {
  for (const [name, opts] of [["POST", { method: "POST", path: "/sink", body: Buffer.from("hello") }], ["WebSocket upgrade", { upgrade: true, path: "/websocket" }]]) {
    await prepare(find);
    const state = ids().map(([, s]) => s).join(",") || "none";
    const t0 = now(); const tries = [];
    for (let k = 0; k < 400; k += 1) {
      const r = await call(opts); tries.push({ s: +(now() - t0 - (r.ms ?? 0) / 1000).toFixed(2), st: r.status ?? r.error, ms: r.ms });
      if (r.status === 200 || r.status === 101) break; await sleep(250);
    }
    const last = tries[tries.length - 1];
    const rec = { found: find, stateBefore: state, test: name, firstAnswer: tries[0], tries: tries.length, secondsToSuccess: +(now() - t0).toFixed(2), last };
    console.log(JSON.stringify(rec)); log(out, rec);
  }
}
