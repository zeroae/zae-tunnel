// PROTOTYPE, throwaway (#451). Run it from app/, as README.md says.
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { chromium } from "playwright-core";

const T = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".wasm": "application/wasm",
};
const b = await chromium.launch();
console.log("chromium", b.version());
let csp;
let release = "1";
const s = http.createServer((q, a) => {
  const u = new URL(q.url, "http://x");
  if (u.pathname === "/blank")
    return a
      .writeHead(200, {
        "content-type": "text/html",
        ...(csp ? { "content-security-policy": csp } : {}),
      })
      .end("<title>t</title>");
  if (u.pathname === "/w.js")
    return a
      .writeHead(200, {
        "content-type": "text/javascript",
        "access-control-allow-origin": "*",
        "cache-control": "no-store",
      })
      .end(
        `const id=Math.random().toString(36).slice(2,6);onconnect=(e)=>e.ports[0].postMessage("code of release ${release}, worker "+id)`,
      );
  const f = path.join("copied", u.pathname === "/" ? "index.html" : u.pathname);
  if (!fs.existsSync(f)) return a.writeHead(404).end();
  a.writeHead(200, { "content-type": T[path.extname(f)] }).end(
    fs.readFileSync(f),
  );
});
await new Promise((r) => s.listen(0, "127.0.0.1", r));
const P = s.address().port,
  O = `http://127.0.0.1:${P}`;
{
  const p = await b.newPage();
  await p.goto(O);
  console.log(
    "esbuild, with the worker as one file and core.wasm copied beside:",
    await (await p.waitForFunction(() => window.result)).jsonValue(),
  );
  await p.close();
}
const tab = async (ctx) => {
  const p = await ctx.newPage();
  await p.goto(`${O}/blank`);
  return p;
};
const make = (p, url, opts) =>
  p.evaluate(
    ([u, o]) =>
      new Promise((ok) => {
        try {
          const w = new SharedWorker(u, o);
          w.onerror = (e) =>
            ok("error event: " + (e.message ?? "(no message)"));
          w.port.onmessage = (e) => ok(e.data);
          setTimeout(() => ok("silent"), 2500);
        } catch (e) {
          ok("throws " + e.name + ": " + e.message);
        }
      }),
    [url, opts],
  );
const pair = async (name, a, c, between) => {
  release = "1";
  const ctx = await b.newContext();
  const p = await tab(ctx),
    q = await tab(ctx);
  const r1 = await make(p, ...a);
  between?.();
  const r2 = await make(q, ...c);
  console.log(`${name}\n   tab 1: ${r1}\n   tab 2: ${r2}`);
  await ctx.close();
};
const m = { type: "module" };
await pair(
  "same URL and name, new release served meanwhile",
  ["/w.js", m],
  ["/w.js", m],
  () => {
    release = "2";
  },
);
await pair(
  "the release in the name",
  ["/w.js", { ...m, name: "r1" }],
  ["/w.js", { ...m, name: "r2" }],
  () => {
    release = "2";
  },
);
await pair(
  "extendedLifetime in one tab only",
  ["/w.js", { ...m, extendedLifetime: true }],
  ["/w.js", m],
);
await pair(
  "the other way round",
  ["/w.js", m],
  ["/w.js", { ...m, extendedLifetime: true }],
);
{
  const ctx = await b.newContext();
  const p = await tab(ctx);
  console.log(
    "from another origin (a CDN):",
    await make(p, `http://localhost:${P}/w.js`, m),
  );
  console.log("a file that is not there:", await make(p, "/none.js", m));
  csp = "worker-src 'none'";
  const q = await tab(ctx);
  console.log("CSP that forbids workers:", await make(q, "/w.js", m));
  csp = "script-src 'self'";
  const r = await tab(ctx);
  console.log("CSP script-src 'self':", await make(r, "/w.js", m));
  await ctx.close();
}
await b.close();
s.closeAllConnections();
s.close();
