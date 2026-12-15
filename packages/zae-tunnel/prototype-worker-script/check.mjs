// PROTOTYPE, throwaway (#451). Run it from app/, as README.md says.
import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { chromium } from "playwright-core";

const T = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".wasm": "application/wasm",
};
const root = process.cwd();
const b = await chromium.launch();
const look = async (name, url) => {
  const c = await b.newContext();
  const p = await c.newPage();
  const errs = [];
  p.on("pageerror", (e) => errs.push(e.message));
  p.on("requestfailed", (r) => errs.push("failed " + r.url()));
  p.on(
    "response",
    (r) =>
      r.status() > 399 &&
      !r.url().includes("favicon") &&
      errs.push(r.status() + " " + new URL(r.url()).pathname),
  );
  await p.goto(url);
  const got = await p
    .waitForFunction(() => window.result, null, { timeout: 15000 })
    .then(
      (h) => h.jsonValue(),
      () => "no result",
    );
  console.log(name.padEnd(14), got, errs.length ? JSON.stringify(errs) : "");
  await c.close();
};
const serve = (dir, map = false) =>
  new Promise((r) => {
    const s = http.createServer((q, a) => {
      let f = path.join(dir, new URL(q.url, "http://x").pathname);
      if (f.endsWith("/")) f += "index.html";
      if (!fs.existsSync(f)) return a.writeHead(404).end();
      let body = fs.readFileSync(f);
      if (map && f.endsWith("index.html"))
        body = String(body).replace(
          "<script",
          `<script type="importmap">{"imports":{"fake-tunnel":"/node_modules/fake-tunnel/dist/browser.js"}}</script><script`,
        );
      a.writeHead(200, {
        "content-type": T[path.extname(f)] ?? "application/octet-stream",
      }).end(body);
    });
    s.listen(0, "127.0.0.1", () => r(s));
  });
{
  const s = await serve(root, true);
  await look("no bundler", `http://127.0.0.1:${s.address().port}/`);
  s.close();
}
for (const d of fs.readdirSync(root).filter((d) => d.startsWith("out-"))) {
  const s = await serve(path.join(root, d));
  await look(d, `http://127.0.0.1:${s.address().port}/`);
  s.close();
}
const dev = async (name, args) => {
  const v = spawn(
    "npx",
    ["vite", "--port", "5199", "--strictPort", "--host", "127.0.0.1", ...args],
    { detached: true, stdio: "ignore" },
  );
  for (let i = 0; i < 50; i++) {
    if (
      await fetch("http://127.0.0.1:5199/").then(
        (r) => r.ok,
        () => false,
      )
    )
      break;
    await new Promise((r) => setTimeout(r, 200));
  }
  await look(name, "http://127.0.0.1:5199/");
  process.kill(-v.pid);
  await new Promise((r) => setTimeout(r, 500));
};
await dev("vite dev", []);
fs.writeFileSync(
  "ex.config.mjs",
  `export default { optimizeDeps: { exclude: ["fake-tunnel"] } };`,
);
await dev("vite dev, excl", ["--config", "ex.config.mjs"]);
await b.close();
process.exit(0);
