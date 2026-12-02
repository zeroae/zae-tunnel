// PROTOTYPE driver: broker stand-in (grant signer), native agent process, dev server, headless browser.
import { chromium, firefox } from "playwright-core"; import os from "node:os"; import fs from "node:fs"; import crypto from "node:crypto"; import { spawn } from "node:child_process"; import { serve } from "./server.mjs";
const AGENT_PORT = 19500, WEB_PORT = 19501, MB = Number(process.env.MB || 100);
const hexOf = b => Buffer.from(b).toString("hex"), b64u = b => Buffer.from(b).toString("base64url");
// throwaway keys, made now, never written to disk
const broker = crypto.generateKeyPairSync("ed25519"), agentKey = crypto.generateKeyPairSync("x25519");
const raw = (k, f) => Buffer.from(k.export({ format: "jwk" })[f], "base64url");
const BROKER_PK = raw(broker.publicKey, "x"), AGENT_PK = raw(agentKey.publicKey, "x"), AGENT_SK = raw(agentKey.privateKey, "d");
function sign(claims) {
  const h = b64u(JSON.stringify({ alg: "EdDSA", typ: "JWT" })), p = b64u(JSON.stringify(claims)), m = `${h}.${p}`;
  return `${m}.${b64u(crypto.sign(null, Buffer.from(m), broker.privateKey))}`;
}
const jwk = x => ({ jwk: { kty: "OKP", crv: "X25519", x } });
function signGrant(kind, cnfX) {
  const base = { tun: "tun-1", own: "owner-1", exp: Math.floor(Date.now() / 1000) + 300, cnf: jwk(cnfX), proto: "noise-ik-25519-chachapoly-sha256" };
  switch (kind) {
    case "wrongkey": return sign({ ...base, cnf: jwk(b64u(crypto.randomBytes(32))) });
    case "expired": return sign({ ...base, exp: base.exp - 400 });
    case "unknownproto": return sign({ ...base, proto: "noise-xx-448-aesgcm-blake2b" });
    case "tampered": { const [h, , s] = sign(base).split("."); return `${h}.${b64u(JSON.stringify({ ...base, tun: "tun-2" }))}.${s}`; }
    default: return sign(base);
  }
}
const log = fs.openSync("agent.log", "w");
const agent = spawn("target/release/zt-agent", ["serve", String(AGENT_PORT)], { env: { ...process.env, AGENT_SK: hexOf(AGENT_SK), BROKER_PK: hexOf(BROKER_PK) }, stdio: ["ignore", log, log] });
console.log("agent pid", agent.pid); await new Promise(r => setTimeout(r, 500));
const web = await serve(WEB_PORT);
const cfg = { url: `ws://127.0.0.1:${AGENT_PORT}`, agentPk: hexOf(AGENT_PK), brokerPk: hexOf(BROKER_PK), mb: MB };
const chromePath = `${os.homedir()}/.cache/ms-playwright/chromium-1255/chrome-linux-arm64/chrome`;
const ffDir = fs.readdirSync(`${os.homedir()}/.cache/ms-playwright`).find(d => d.startsWith("firefox"));
const targets = [["chromium", () => chromium.launch({ executablePath: chromePath })]];
if (ffDir) targets.push(["firefox", () => firefox.launch()]); else console.log("firefox: no Playwright Firefox in ~/.cache/ms-playwright, skipped");
try {
  for (const [name, launch] of targets) {
    const b = await launch(); const p = await b.newPage();
    p.on("pageerror", e => console.log("pageerror:", e.message));
    await p.exposeFunction("signGrant", signGrant);
    await p.goto(`http://localhost:${WEB_PORT}/demo.html`); await p.waitForFunction("window.ready", null, { timeout: 30000 });
    console.log(`== ${name} ${b.version()}`);
    for (const kind of ["wrongagent", "wrongkey", "tampered", "expired", "unknownproto", "ok"]) {
      const r = await p.evaluate(([k, c]) => window.run(k, c), [kind, cfg]);
      console.log(`-- ${kind}:`, JSON.stringify(r.refused ? { refused: r.refused, helloBytes: r.helloBytes, grantBytes: r.grantBytes } : r, (k, v) => typeof v === "number" ? Math.round(v * 1000) / 1000 : v));
    }
    await b.close();
  }
} finally { web.close(); agent.kill(); console.log("agent stopped"); console.log("--- agent.log"); console.log(fs.readFileSync("agent.log", "utf8")); }
