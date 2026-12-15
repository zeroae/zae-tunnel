// PROTOTYPE, throwaway: which tab a service worker can trace a request to (#441).
import http from "node:http";
import { chromium } from "playwright-core";

const APP = `<!doctype html><title>app</title><body><script>navigator.serviceWorker.register("/sw.js");
navigator.serviceWorker.onmessage=(e)=>{if(e.data==="who")e.ports[0].postMessage(sessionStorage.getItem("tab"))};navigator.serviceWorker.startMessages()</script>`;
const SW = `addEventListener("install",()=>skipWaiting());addEventListener("activate",(e)=>e.waitUntil(clients.claim()));
const ask=(c)=>new Promise((ok)=>{const m=new MessageChannel();m.port1.onmessage=(e)=>ok(e.data);c.postMessage("who",[m.port2]);setTimeout(()=>ok("no answer"),700)});
addEventListener("fetch",(e)=>{const u=new URL(e.request.url);if(!u.pathname.startsWith("/_zaet/"))return;
 e.waitUntil((async()=>{const c=e.clientId?await clients.get(e.clientId):undefined;
  const r={what:u.search.slice(1),mode:e.request.mode,dest:e.request.destination,clientId:e.clientId?"set":"(none)",client:c?new URL(c.url).pathname+" "+c.frameType:"-",tab:c?await ask(c):"-"};
  await fetch("/log",{method:"POST",body:JSON.stringify(r)})})());
 if(e.request.mode==="navigate")return e.respondWith(new Response('<title>device</title><body><img src="pic.png?img-inside-'+u.search.slice(1)+'">',{headers:{"content-type":"text/html"}}));
 e.respondWith(new Response("x"))});`;
const rows = [];
const server = http.createServer((q, s) => {
  let b = "";
  q.on("data", (d) => (b += d));
  q.on("end", () => {
    if (q.url === "/log") {
      rows.push(JSON.parse(b));
      return s.end();
    }
    if (q.url === "/sw.js")
      return s.writeHead(200, { "content-type": "text/javascript" }).end(SW);
    s.writeHead(200, { "content-type": "text/html" }).end(APP);
  });
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const O = `http://127.0.0.1:${server.address().port}`;
const b = await chromium.launch();
const ctx = await b.newContext();
console.log("chromium", b.version());
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const tab = async (n) => {
  const p = await ctx.newPage();
  await p.goto(O);
  await p.waitForFunction(() => navigator.serviceWorker.controller);
  await p.evaluate((n) => sessionStorage.setItem("tab", n), n);
  return p;
};
const one = await tab("tab 1"),
  two = await tab("tab 2");
for (const [p, n] of [
  [one, 1],
  [two, 2],
]) {
  await p.evaluate((n) => {
    const i = new Image();
    i.src = `/_zaet/d/h/a.png?img-in-tab-${n}`;
    document.body.append(i);
    const f = document.createElement("iframe");
    f.src = `/_zaet/d/h/f.html?frame-in-tab-${n}`;
    document.body.append(f);
    const w = document.createElement("video");
    w.src = `/_zaet/d/h/v.webm?video-in-tab-${n}`;
    document.body.append(w);
    fetch(`/_zaet/d/h/x?fetch-in-tab-${n}`);
  }, n);
  await wait(1500);
}
const open = async (name, how) => {
  const [p] = await Promise.all([ctx.waitForEvent("page"), one.evaluate(how)]);
  await p.waitForLoadState();
  await wait(900);
  console.log(
    name,
    "sessionStorage tab =",
    await p.evaluate(() => sessionStorage.getItem("tab")),
  );
};
await open("link target=_blank to the device:", () => {
  const a = document.createElement("a");
  a.href = "/_zaet/d/h/l.html?link-new-tab";
  a.target = "_blank";
  document.body.append(a);
  a.click();
});
await open("link target=_blank to the app:   ", () => {
  const a = document.createElement("a");
  a.href = "/";
  a.target = "_blank";
  document.body.append(a);
  a.click();
});
await open("link target=_blank rel=opener:   ", () => {
  const a = document.createElement("a");
  a.href = "/";
  a.target = "_blank";
  a.rel = "opener";
  document.body.append(a);
  a.click();
});
await open("window.open to the app:          ", () => {
  window.open("/");
});
const t = await ctx.newPage();
await t.goto(`${O}/_zaet/d/h/t.html?typed-in-new-tab`);
await wait(1200);
console.table(rows);
await b.close();
server.closeAllConnections();
server.close();
