// PROTOTYPE, throwaway (#450): a request whose answer never comes, what Chromium does to it, and to the streams beside it.
import http from "node:http";
import { chromium } from "playwright-core";

const SW = `const me=Math.random().toString(36).slice(2,6),say=(w)=>fetch("/log?"+encodeURIComponent(me+" "+w));say("worker started");
addEventListener("install",()=>skipWaiting());addEventListener("activate",(e)=>e.waitUntil(clients.claim()));
addEventListener("fetch",(e)=>{const u=new URL(e.request.url);if(!u.pathname.startsWith("/_zaet/"))return;const n=u.pathname.slice(7);
 if(n.startsWith("hang")){e.request.signal.addEventListener("abort",()=>say("signal aborted for "+n));return e.respondWith(new Promise(()=>{}))}
 if(n.startsWith("late")){e.request.signal.addEventListener("abort",()=>say("signal aborted for "+n));return e.respondWith(new Promise((ok)=>setTimeout(()=>ok(new Response("late")),4000)))}
 if(n.startsWith("limit"))return e.respondWith(new Promise((ok)=>setTimeout(()=>ok(new Response("ours",{status:504})),285000)));
 if(n==="tick"){let i=0,t;return e.respondWith(new Response(new ReadableStream({start(c){t=setInterval(()=>{try{c.enqueue(new TextEncoder().encode("."))}catch{}},1000)},cancel(){clearInterval(t);say("tick cancelled")}})))}
 e.respondWith(new Response("ok"))});`;
const t0 = Date.now();
const at = () => `${((Date.now() - t0) / 1000).toFixed(1)} s`.padStart(8);
const server = http.createServer((q, s) => {
  const u = new URL(q.url, "http://x");
  if (u.pathname === "/log") {
    console.log(at(), decodeURIComponent(u.search.slice(1)));
    return s.end();
  }
  if (u.pathname === "/sw.js")
    return s.writeHead(200, { "content-type": "text/javascript" }).end(SW);
  if (u.pathname.startsWith("/_zaet/")) {
    console.log(at(), "AT THE APP'S SERVER", u.pathname);
    return s.writeHead(404).end();
  }
  s.writeHead(200, { "content-type": "text/html" }).end("<title>app</title>");
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const O = `http://127.0.0.1:${server.address().port}`;
const b = await chromium.launch();
console.log("chromium", b.version());
const p = await b.newPage();
await p.exposeFunction("say", (w) => console.log(at(), "page:", w));
await p.goto(O);
await p.evaluate(async () => {
  await navigator.serviceWorker.register("/sw.js");
  if (!navigator.serviceWorker.controller)
    await new Promise((ok) =>
      navigator.serviceWorker.addEventListener("controllerchange", ok, {
        once: true,
      }),
    );
});
console.log(at(), "given up before its answer:");
await p.evaluate(async () => {
  const a = new AbortController();
  fetch("/_zaet/late-fetch", { signal: a.signal }).catch((e) =>
    say("late-fetch " + e.name),
  );
  const i = new Image();
  i.src = "/_zaet/late-img";
  setTimeout(() => {
    a.abort();
    i.src = "";
    say("both given up");
  }, 500);
});
await new Promise((r) => setTimeout(r, 5500));
console.log(at(), "the long wait begins");
await p.evaluate(() => {
  let n = 0,
    last = Date.now();
  fetch("/_zaet/tick").then(async (r) => {
    const d = r.body.getReader();
    try {
      for (;;) {
        const { done } = await d.read();
        if (done) return say("tick ENDED after " + n);
        n++;
        last = Date.now();
      }
    } catch (e) {
      say("tick CUT after " + n + ": " + e.name + " " + e.message);
    }
  });
  window.ticks = () => `${n} ticks, the last ${Date.now() - last} ms ago`;
  fetch("/_zaet/hang-fetch").then(
    (r) => say("hang-fetch answered " + r.status),
    (e) => say("hang-fetch failed: " + e.name + " " + e.message),
  );
  const i = new Image();
  i.onerror = () => say("hang-img error");
  i.src = "/_zaet/hang-img";
  document.body.append(i);
  const f = document.createElement("iframe");
  f.onload = () => {
    let t;
    try {
      t = f.contentDocument?.URL ?? "(another origin)";
    } catch {
      t = "(not readable)";
    }
    say("hang-frame loaded: " + t);
  };
  f.src = "/_zaet/hang-frame";
  document.body.append(f);
  fetch("/_zaet/limit").then(
    (r) => say("limit answered " + r.status),
    (e) => say("limit failed: " + e.name),
  );
});
for (const s of [120, 280, 290, 299, 303, 310, 325, 335]) {
  await new Promise((r) => setTimeout(r, t0 + 6000 + s * 1000 - Date.now()));
  console.log(
    at(),
    await p.evaluate(() => ticks()),
    "| another request:",
    await p.evaluate(() =>
      Promise.race([
        fetch("/_zaet/ok").then((r) => r.text()),
        new Promise((ok) => setTimeout(() => ok("no answer in 2 s"), 2000)),
      ]).catch((e) => e.message),
    ),
  );
}
await b.close();
server.closeAllConnections();
server.close();
