// PROTOTYPE, throwaway: which navigations under the prefix reach the worker from a boxed document and from another site.
import http from "node:http";
import { chromium } from "playwright-core";
const log = [];
const SW = `addEventListener("install",()=>skipWaiting());addEventListener("activate",(e)=>e.waitUntil(clients.claim()));
addEventListener("fetch",(e)=>{const u=new URL(e.request.url);if(!u.pathname.startsWith("/_zaet/"))return;
 e.respondWith((async()=>{const body=e.request.method==="POST"?await e.request.clone().text():"";
 const h={};for(const[k,v]of e.request.headers)h[k]=v;
 await fetch("/swlog",{method:"POST",body:JSON.stringify({m:e.request.method,mode:e.request.mode,dest:e.request.destination,path:u.pathname,ref:e.request.referrer,body,origin:h.origin??null})});
 return new Response("<title>device</title>device",{headers:{"content-type":"text/html",...(u.pathname.includes("/boxed/")?{"content-security-policy":"sandbox allow-scripts allow-forms"}:{})}})})())});`;
const app = http.createServer((q, s) => { let b = ""; q.on("data", (d) => (b += d)); q.on("end", () => {
  const u = new URL(q.url, "http://x");
  if (u.pathname === "/swlog") { log.push(b); return s.end(); }
  if (u.pathname === "/sw.js") return s.writeHead(200, { "content-type": "text/javascript" }).end(SW);
  if (u.pathname === "/") return s.writeHead(200, { "content-type": "text/html" }).end(`<title>the app</title><script>navigator.serviceWorker.register("/sw.js")</script>`);
  log.push("SERVER " + q.method + " " + q.url); s.writeHead(404).end("server"); }); });
const evil = http.createServer((q, s) => s.writeHead(200, { "content-type": "text/html", ...(q.url.includes("noref") ? { "referrer-policy": "no-referrer" } : {}) }).end("<title>other site</title>"));
await new Promise((r) => app.listen(0, "127.0.0.1", r)); await new Promise((r) => evil.listen(0, "127.0.0.1", r));
const O = `http://127.0.0.1:${app.address().port}`, E = `http://localhost:${evil.address().port}`;
const { spawnSync } = await import("node:child_process");
const probe = await chromium.launch({ channel: "chromium", headless: true }); 
const { execSync } = await import("node:child_process"); const line = execSync("ps -eo args | grep -- '--disable-features=' | grep chrome | grep -v type= | grep -v grep | head -1").toString(); await probe.close();
const DROP = line.split(" ").filter((a) => a.startsWith("--disable-features=")); console.log("dropped flags:", DROP.length, /ThirdPartyStorage/.test(DROP.join()));
const b = await chromium.launch({ channel: "chromium", headless: true, ignoreDefaultArgs: DROP }); const ctx = await b.newContext();
const p = await ctx.newPage(); await p.goto(O); await p.waitForFunction(() => navigator.serviceWorker.controller);
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const show = (n) => { console.log("\n## " + n); if (!log.length) console.log("   (nothing arrived)"); for (const l of log.splice(0)) console.log("   " + l.replaceAll(O, "O").replaceAll(E, "E")); };
const post = (url) => { const f = document.createElement("form"); f.method = "post"; f.action = url; f.innerHTML = "<input name=do value=delete>"; document.body.append(f); f.submit(); };
for (const noref of ["", "noref"]) {
  const q = await ctx.newPage(); await q.goto(`${E}/${noref}`); await q.evaluate(post, `${O}/_zaet/desk/http/delete`); await wait(900); show(`another site posts a form in its own tab ${noref}`);
  await q.goto(`${E}/${noref}`); await q.evaluate((u) => { const i = document.createElement("iframe"); i.src = u; document.body.append(i); }, `${O}/_zaet/desk/http/framed`); await wait(900); show(`another site frames a URL under the prefix ${noref}`);
  await q.goto(`${E}/${noref}`); await q.evaluate((u) => { new Image().src = u; fetch(u + "2", { method: "POST", mode: "no-cors", body: "x" }).catch(() => {}); }, `${O}/_zaet/desk/http/img`); await wait(700); show(`another site asks for an image and posts with fetch ${noref}`); await q.close();
}
const box = async () => { await p.evaluate(() => { document.querySelector("iframe")?.remove(); const i = document.createElement("iframe"); i.src = "/_zaet/boxed/http/a.html"; document.body.append(i); }); await wait(600); log.splice(0); return p.frames().find((f) => f.url().includes("/boxed/")); };
let f = await box(); await f.evaluate(post, `${O}/_zaet/other/http/delete`); await wait(700); show("a boxed document posts a form to another tunnel");
f = await box(); await f.evaluate(() => { const m = document.createElement("meta"); m.name = "referrer"; m.content = "no-referrer"; document.head.append(m); }); await f.evaluate(post, `${O}/_zaet/other/http/delete`); await wait(700); show("the same, hiding its referrer");
f = await box(); await f.evaluate((u) => { const i = document.createElement("iframe"); i.src = u; document.body.append(i); }, `${O}/_zaet/other/http/inner`); await wait(700); show("a boxed document frames another tunnel");
let r = await f.evaluate(() => { try { return frames[0].document.title } catch (e) { return e.name } }); console.log("   it reads that frame:", r);
f = await box(); await f.evaluate(post, `${O}/_zaet/boxed/http/save`); await wait(700); show("a boxed document posts to its own service");
await b.close(); for (const s of [app, evil]) { s.closeAllConnections(); s.close(); }
