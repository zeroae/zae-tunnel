// PROTOTYPE #464: does a session open at ssmmessages.<region>.api.aws with the token that ssm:StartSession gave?
// usage: node ipv6.mjs <StartSession response .json> <host to use>   (host swapped into the StreamUrl)
import { readFileSync } from "node:fs";
import { randomUUID } from "node:crypto";
const [file, host] = process.argv.slice(2);
const r = JSON.parse(readFileSync(file, "utf8"));
const u = new URL(r.StreamUrl);
const original = u.host;
if (host) u.host = host;
const t0 = Date.now();
const ws = new WebSocket(u.toString());
ws.binaryType = "arraybuffer";
const ev = (s) => console.log(`${original === u.host ? "original" : u.host} +${Date.now() - t0}ms ${s}`);
ws.addEventListener("open", () => {
  ev("open (the upgrade was accepted)");
  ws.send(JSON.stringify({ MessageSchemaVersion: "1.0", RequestId: randomUUID(), TokenValue: r.TokenValue }));
  ev("sent OpenDataChannel with the token");
});
ws.addEventListener("message", (m) => ev(`frame ${m.data.byteLength ?? m.data.length} bytes`));
ws.addEventListener("close", (c) => ev(`closed code=${c.code} reason=${c.reason}`));
ws.addEventListener("error", (e) => ev(`error ${e.message ?? ""}`));
setTimeout(() => { ev("done"); process.exit(0); }, 8000);
