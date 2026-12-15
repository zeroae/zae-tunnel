// PROTOTYPE #464: WebSockets through CloudFront. Throwaway.
// usage: node ws.mjs <https base> <label> <quietMin> <pingMin> [--ping-every 30]
// Opens /websocket twice: one that sends nothing for <quietMin> minutes, then a message; one that sends a message
// every 30 s for <pingMin> minutes. Prints each event with the time since its start.
import { now } from "./lib.mjs";
const [base, label, quietMin, pingMin] = process.argv.slice(2);
const secret = process.env.PROTO_SECRET;
const extra = process.env.EXTRA_HEADERS ? JSON.parse(process.env.EXTRA_HEADERS) : {};
const url = base.replace("https", "wss") + "/websocket";

function open(name) {
  const t0 = now();
  const ev = (s) => console.log(`${label} ${name} +${(now() - t0).toFixed(1)}s ${s}`);
  const ws = new WebSocket(url, { headers: { "x-proto-secret": secret, ...extra } });
  const st = { ws, ev, t0, closedAt: null, echoes: 0, opened: null };
  ws.addEventListener("open", () => { st.opened = now() - t0; ev("open"); });
  ws.addEventListener("message", (m) => { st.echoes += 1; if (st.echoes <= 3 || st.echoes % 20 === 0) ev(`echo ${String(m.data).slice(0, 20)} (#${st.echoes})`); });
  ws.addEventListener("close", (c) => { st.closedAt = now() - t0; ev(`CLOSED code=${c.code} reason=${c.reason}`); });
  ws.addEventListener("error", (e) => ev(`error ${e.message ?? ""}`));
  return st;
}
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const quiet = open("quiet");
const ping = open("ping");
const tEnd = Date.now() + Number(pingMin) * 60_000;
let quietSent = false;
let n = 0;
while (Date.now() < tEnd) {
  await wait(Math.min(30_000, Math.max(0, tEnd - Date.now())));
  if (ping.ws.readyState === 1) ping.ws.send(`ping ${++n}`);
  if (!quietSent && now() - quiet.t0 >= Number(quietMin) * 60) {
    quietSent = true;
    if (quiet.ws.readyState === 1) { quiet.ev("sending a message after the quiet time"); quiet.ws.send("after quiet"); }
    else quiet.ev(`already closed: it was closed at +${quiet.closedAt?.toFixed(1)}s`);
  }
  if (ping.closedAt) break;
}
await wait(2000);
console.log(`${label} DONE quiet.closedAt=${quiet.closedAt} ping.closedAt=${ping.closedAt} pingEchoes=${ping.echoes}/${n} quietEchoes=${quiet.echoes}`);
process.exit(0);
