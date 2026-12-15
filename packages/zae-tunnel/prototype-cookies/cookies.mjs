// PROTOTYPE, throwaway (#445): what a service worker sees and gives of cookies.
import http from "node:http";
import { chromium } from "playwright-core";

const SW = `addEventListener("install",()=>skipWaiting());addEventListener("activate",(e)=>e.waitUntil(clients.claim()));
addEventListener("fetch",(e)=>{const u=new URL(e.request.url);if(!u.pathname.startsWith("/_zaet/"))return;
 const r=new Response("<title>device</title>",{headers:{"content-type":"text/html","set-cookie":"device=1; Path=/"}});
 fetch("/log?"+encodeURIComponent((e.request.mode+" "+e.request.destination).padEnd(18)+" the worker sees cookie: "+e.request.headers.get("cookie")+", names: "+[...e.request.headers.keys()].join(" ")+" | Set-Cookie on its own answer: "+r.headers.get("set-cookie")));
 e.respondWith(r)});`;
const server = http.createServer((q, s) => {
  const u = new URL(q.url, "http://x");
  if (u.pathname === "/log") {
    console.log(decodeURIComponent(u.search.slice(1)));
    return s.end();
  }
  if (u.pathname === "/sw.js")
    return s.writeHead(200, { "content-type": "text/javascript" }).end(SW);
  if (u.pathname === "/api") return s.end(q.headers.cookie ?? "(none)");
  s.writeHead(200, {
    "content-type": "text/html",
    "set-cookie": ["app=secret; HttpOnly; SameSite=Strict", "seen=1"],
  }).end("<title>app</title>");
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const O = `http://127.0.0.1:${server.address().port}`;
const b = await chromium.launch();
console.log("chromium", b.version());
const c = await b.newContext();
const p = await c.newPage();
await p.goto(O);
await p.evaluate(async () => {
  await navigator.serviceWorker.register("/sw.js");
  if (!navigator.serviceWorker.controller)
    await new Promise((ok) =>
      navigator.serviceWorker.addEventListener("controllerchange", ok, {
        once: true,
      }),
    );
  await fetch("/_zaet/d/h/a", { credentials: "include" });
  const i = new Image();
  i.src = "/_zaet/d/h/i";
  const f = document.createElement("iframe");
  f.src = "/_zaet/d/h/f";
  document.body.append(f);
  await new Promise((ok) => (f.onload = ok));
});
console.log(
  "cookies the browser has after that:",
  (await c.cookies()).map((k) => k.name).join(" "),
);
console.log(
  "a trusted document's document.cookie reads:",
  await p.frames()[1].evaluate(() => document.cookie),
);
await p.frames()[1].evaluate(() => {
  document.cookie = "csrf=from-the-device";
  document.cookie = "scoped=1; Path=/_zaet/d/h/";
});
console.log(
  "after it wrote two, the app's own server gets:",
  await p.evaluate(() => fetch("/api").then((r) => r.text())),
);
await b.close();
server.closeAllConnections();
server.close();
