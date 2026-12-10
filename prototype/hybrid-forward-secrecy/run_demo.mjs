// PROTOTYPE. Starts the native agent and a file server, drives headless Chromium, stops both.
import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { chromium } from "playwright-core";

const AGENT_PORT = 19520, WEB_PORT = 19521, MB = Number(process.env.MB || 10);
const TODAY = "Noise_IK_25519_ChaChaPoly_SHA256";
const HFS = "Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256";

const agent = spawn("target/release/agent", [String(AGENT_PORT), String(MB)], { stdio: ["ignore", "pipe", "pipe"] });
let agentLog = "";
agent.stderr.on("data", (d) => (agentLog += d));
const key = await new Promise((resolve, reject) => {
  agent.stdout.once("data", (d) => resolve(String(d).trim()));
  agent.once("exit", () => reject(new Error(`agent did not start: ${agentLog}`)));
});

const types = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm" };
const web = http.createServer((req, res) => {
  const file = path.join("web", path.normalize(req.url));
  if (!fs.existsSync(file) || !fs.statSync(file).isFile()) return res.writeHead(404).end();
  res.writeHead(200, { "content-type": types[path.extname(file)] }).end(fs.readFileSync(file));
});
await new Promise((resolve) => web.listen(WEB_PORT, "127.0.0.1", resolve));

const base = `${os.homedir()}/.cache/ms-playwright/chromium-1255`;
const executablePath = process.env.CHROMIUM || [`${base}/chrome-linux-arm64/chrome`, `${base}/chrome-linux64/chrome`].find((p) => fs.existsSync(p));
let browser;
try {
  browser = await chromium.launch({ executablePath });
  const page = await browser.newPage();
  page.on("pageerror", (e) => console.log("pageerror:", e.message));
  await page.goto(`http://localhost:${WEB_PORT}/demo.html`);
  await page.waitForFunction("window.ready", null, { timeout: 30000 });
  console.log(`== chromium ${browser.version()}, headless`);
  const cfg = { url: `ws://127.0.0.1:${AGENT_PORT}`, key, mb: MB };
  for (const [what, extra] of [["today", { protocol: TODAY }], ["hfs", { protocol: HFS }], ["hfs, wrong X25519 key for the tunnel", { protocol: HFS, wrongKey: true }]]) {
    const result = await page.evaluate((c) => window.run(c), { ...cfg, ...extra });
    console.log(`-- ${what}: ${JSON.stringify(result, null, 1)}`);
  }
} finally {
  await browser?.close();
  web.close();
  agent.kill();
  console.log("--- agent's log");
  console.log(agentLog.trim());
}
