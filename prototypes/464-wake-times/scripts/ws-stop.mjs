// PROTOTYPE #464: what a client sees when the edge machine is stopped under an open WebSocket, and what becomes of the
// session to the device (live at AWS, or ended). usage: node ws-stop.mjs [stop|hibernate]
import { readFileSync } from "node:fs";
import { aws, now, sleep, log, endSessions } from "./lib.mjs";
const cfg = JSON.parse(readFileSync(process.env.CFG, "utf8")).ec2;
const secret = process.env.PROTO_SECRET, out = process.env.OUT, node = process.env.NODE_ID;
const how = process.argv[2] === "hibernate" ? ["--hibernate"] : [];
const active = () => aws("ssm", "describe-sessions", "--state", "Active", "--filters", `key=Target,value=${node}`, "--query", "length(Sessions)", "--output", "text");
const state = () => aws("ec2", "describe-instances", "--instance-ids", cfg.instanceId, "--query", "Reservations[0].Instances[0].State.Name", "--output", "text");
if (state() !== "running") { aws("ec2", "start-instances", "--instance-ids", cfg.instanceId); aws("ec2", "wait", "instance-running", "--instance-ids", cfg.instanceId); await sleep(30000); }
endSessions(node); await sleep(3000);
const t0 = now(); const ev = (s) => { const l = `+${(now() - t0).toFixed(1)}s ${s}`; console.log(l); log(out, { how: process.argv[2] ?? "stop", t: now(), s }); };
const ws = new WebSocket("wss://" + cfg.domainOg + "/websocket", { headers: { "x-proto-secret": secret } });
let closed = false;
ws.addEventListener("open", () => ev("websocket open"));
ws.addEventListener("message", (m) => ev(`echo ${m.data}`));
ws.addEventListener("close", (c) => { closed = true; ev(`CLOSED code=${c.code} reason=${c.reason}`); });
ws.addEventListener("error", () => ev("error event"));
await sleep(2000); ws.send("before the stop"); await sleep(3000);
ev(`live sessions at AWS: ${active()}`);
aws("ec2", "stop-instances", "--instance-ids", cfg.instanceId, ...how); ev("stop-instances called");
let sent = 0;
for (let k = 0; k < 40; k += 1) { if (ws.readyState === 1 && sent < 6) { ws.send(`msg ${++sent}`); } await sleep(5000); if (k % 3 === 2) ev(`machine ${state()}; live sessions at AWS: ${active()}; websocket ${closed ? "closed" : "open"}`); }
ev(`final: machine ${state()}; live sessions at AWS: ${active()}`);
