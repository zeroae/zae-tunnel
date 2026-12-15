// PROTOTYPE, throwaway (#444): what misses a service worker, and what brings it back.

import { execFileSync } from "node:child_process";
import http from "node:http";
import { chromium } from "playwright-core";

const key = (k) =>
  execFileSync("python3", [new URL("./key.py", import.meta.url).pathname, k]);
const SVG = '<svg xmlns="http://www.w3.org/2000/svg" width="7" height="7"/>';
const SW = `addEventListener("install",()=>skipWaiting());addEventListener("activate",(e)=>e.waitUntil(clients.claim()));
addEventListener("message",(e)=>{if(e.data==="claim")e.waitUntil(clients.claim())});
addEventListener("fetch",(e)=>{const u=new URL(e.request.url);if(!u.pathname.startsWith("/_zaet/"))return;
 const nav=e.request.mode==="navigate",h=nav?{"content-security-policy":"sandbox allow-scripts"}:{};
 if(u.pathname.endsWith(".svg"))return e.respondWith(new Response(${JSON.stringify(SVG)},{headers:{...h,"content-type":"image/svg+xml"}}));
 if(u.pathname.endsWith(".html"))return e.respondWith(new Response("<title>device</title>from the device",{headers:{...h,"content-type":"text/html"}}));
 if(u.pathname.endsWith(".bin"))return e.respondWith(new Response("from the device",{headers:{...h,"content-type":"application/octet-stream","content-disposition":"attachment; filename=report.bin"}}));
 if(u.pathname.endsWith(".zip"))return e.respondWith(new Response("from the device",{headers:{...h,"content-type":"application/zip"}}));
 e.respondWith(new Response("?"))});`;
const PAGE = `<!doctype html><title>app</title><body><img id=i src="/_zaet/d/h/markup.svg"><iframe id=f src="/_zaet/d/h/markup.html"></iframe>
<script>window.atLoad=navigator.serviceWorker.controller!==null;navigator.serviceWorker.register("/sw.js").then(()=>window.registered=true);</script>`;
let missed = [];
let spa = false;
const server = http.createServer((q, s) => {
  const u = new URL(q.url, "http://x");
  if (u.pathname.startsWith("/_zaet/")) {
    missed.push(u.pathname.split("/").pop());
    if (spa)
      return s
        .writeHead(200, { "content-type": "text/html" })
        .end("<title>app</title>THE APP ITSELF");
    return s
      .writeHead(404, {
        "cache-control": "no-store",
        "content-type": "text/plain",
      })
      .end("not caught");
  }
  if (u.pathname === "/sw.js")
    return s.writeHead(200, { "content-type": "text/javascript" }).end(SW);
  if (u.pathname === "/favicon.ico") return s.writeHead(404).end();
  s.writeHead(200, { "content-type": "text/html" }).end(PAGE);
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const O = `http://127.0.0.1:${server.address().port}`;
const b = await chromium.launch({ headless: false });
console.log("chromium", b.version());
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const state = (p) =>
  p.evaluate(() => ({
    controlledAtLoad: atLoad,
    controlledNow: navigator.serviceWorker.controller !== null,
    img: document.getElementById("i").naturalWidth ? "loaded" : "broken",
    workerSawImg: performance
      .getEntriesByName(document.getElementById("i").src)
      .map((e) => e.workerStart > 0),
  }));
const frame = (p) =>
  p
    .frames()[1]
    ?.evaluate(() => document.body.innerText)
    .catch(() => "(no document)");
const show = async (p, name) => {
  console.log(
    name.padEnd(34),
    JSON.stringify(await state(p)),
    "frame:",
    await frame(p),
    "| at the app's server:",
    missed.splice(0).join(" ") || "-",
  );
};
const ctx = await b.newContext({ acceptDownloads: true });
const p = await ctx.newPage();
await p.goto(O);
await wait(1200);
await show(p, "first load");
await p.evaluate(() => {
  const i = document.getElementById("i");
  i.src = i.src;
  const f = document.getElementById("f");
  f.src = f.src;
});
await wait(700);
await show(p, "  src set again");
await p.reload();
await wait(900);
await show(p, "ordinary reload");
await p.bringToFront();
await p.mouse.click(500, 400);
await wait(200);
missed = [];
key("Control_L+Shift_L+r");
await wait(1500);
await show(p, "Ctrl+Shift+R, pressed");
await p.evaluate(async () => {
  const r = await navigator.serviceWorker.ready;
  const c = new Promise((ok) =>
    navigator.serviceWorker.addEventListener("controllerchange", ok, {
      once: true,
    }),
  );
  r.active.postMessage("claim");
  await c;
});
await show(p, "  the worker asked to claim");
await p.evaluate(() => {
  const i = document.getElementById("i");
  i.src = i.src;
  const f = document.getElementById("f");
  f.src = f.src;
});
await wait(700);
await show(p, "  src set again");
const dl = async (name, html) => {
  missed = [];
  const got = p.waitForEvent("download", { timeout: 2500 }).then(
    async (d) => {
      const s = await d.createReadStream().catch(() => null);
      let t = "";
      if (s) for await (const c of s) t += c;
      return `saved ${d.suggestedFilename()}: "${t || (await d.failure())}"`;
    },
    () => "no download",
  );
  await p.evaluate((h) => {
    document.getElementById("dl")?.remove();
    const d = document.createElement("div");
    d.id = "dl";
    d.innerHTML = h;
    document.body.append(d);
    d.querySelector("a,button").click();
  }, html);
  console.log(
    name.padEnd(46),
    await got,
    "| at the app's server:",
    missed.splice(0).join(" ") || "-",
  );
  await wait(200);
};
await dl(
  "<a href> , Content-Disposition: attachment",
  `<a href="/_zaet/d/h/report.bin">x</a>`,
);
await dl(
  "<a href target=_blank>, the same",
  `<a target=_blank href="/_zaet/d/h/report.bin">x</a>`,
);
await dl(
  "<a href>, a zip with no disposition",
  `<a href="/_zaet/d/h/files.zip">x</a>`,
);
await dl("<a download href>", `<a download href="/_zaet/d/h/report.bin">x</a>`);
await dl(
  "fetch, then a blob: with <a download>",
  `<button onclick="fetch('/_zaet/d/h/report.bin').then(r=>r.blob()).then(b=>{const a=document.createElement('a');a.href=URL.createObjectURL(b);a.download='report.bin';a.click()})">x</button>`,
);
for (const t of ["embed", "object"]) {
  missed = [];
  await p.evaluate((t) => {
    const e = document.createElement(t);
    e[t === "embed" ? "src" : "data"] = `/_zaet/d/h/${t}.svg`;
    document.body.append(e);
  }, t);
  await wait(600);
  console.log(
    `<${t}>`.padEnd(46),
    "at the app's server:",
    missed.splice(0).join(" ") || "-",
  );
}
missed = [];
await p.evaluate(() => {
  const l = document.createElement("link");
  l.rel = "prefetch";
  l.href = "/_zaet/d/h/prefetch.svg";
  document.head.append(l);
  navigator.sendBeacon("/_zaet/d/h/beacon");
  fetch("/_zaet/d/h/keepalive", { keepalive: true });
});
await wait(600);
console.log(
  "prefetch, sendBeacon, fetch keepalive".padEnd(46),
  "at the app's server:",
  missed.splice(0).join(" ") || "-",
);
{
  spa = true;
  const c2 = await b.newContext();
  const q = await c2.newPage();
  await q.goto(O);
  await wait(1200);
  console.log(
    "a server that answers every path with the app:",
    "frame shows:",
    await frame(q),
  );
  await c2.close();
}
await b.close();
server.closeAllConnections();
server.close();
