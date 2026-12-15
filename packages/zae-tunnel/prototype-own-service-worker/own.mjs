// PROTOTYPE, throwaway (#452): our part as a module that a worker's file imports, alone and inside an app's own worker.
import http from "node:http";
import { chromium } from "playwright-core";

let release = 1;
const PART =
  () => `export function tunnel({prefix="/_zaet/",trusted=[],takeOver=true}={}){
 if(takeOver)addEventListener("install",()=>skipWaiting());
 addEventListener("message",(e)=>{if(e.data?.zaet==="hello"){e.waitUntil(clients.claim());e.ports[0].postMessage({release:${release},prefix,trusted})}});
 addEventListener("fetch",(e)=>{const u=new URL(e.request.url);if(u.origin!==location.origin||!u.pathname.startsWith(prefix))return;e.stopImmediatePropagation();e.respondWith(new Response("OURS release ${release}"))})}`;
const THEIRS = `addEventListener("fetch",(e)=>{e.respondWith((async()=>{const r=await fetch(e.request);return new Response("THEIRS("+await r.text()+")",{headers:r.headers})})())});`;
const files = {
  "/sw.js": () =>
    `import {tunnel} from "./zae-tunnel/service-worker.js";tunnel({trusted:["desk/editor"]});`,
  "/own-first.js": () =>
    `import {tunnel} from "./zae-tunnel/service-worker.js";tunnel({takeOver:false});${THEIRS}`,
  "/own-last.js": () =>
    `import {tunnel} from "./zae-tunnel/service-worker.js";${THEIRS}tunnel({takeOver:false});`,
  "/without.js": () =>
    `addEventListener("install",()=>skipWaiting());addEventListener("activate",(e)=>e.waitUntil(clients.claim()));${THEIRS}`,
  "/classic.js": () => `importScripts("/zae-tunnel/service-worker.js");`,
  "/zae-tunnel/service-worker.js": PART,
};
let asked = 0;
const server = http.createServer((q, s) => {
  const u = new URL(q.url, "http://x");
  const f = files[u.pathname];
  if (f) {
    if (u.pathname.startsWith("/zae-tunnel/")) asked++;
    return s
      .writeHead(200, {
        "content-type": "text/javascript",
        "cache-control": "max-age=3600",
      })
      .end(f());
  }
  if (u.pathname.startsWith("/_zaet/") || u.pathname.endsWith(".js"))
    return s.writeHead(404).end("the app's server: 404");
  if (u.pathname === "/data") return s.end("data");
  s.writeHead(200, { "content-type": "text/html" }).end("<title>app</title>");
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const O = `http://127.0.0.1:${server.address().port}`;
const b = await chromium.launch();
console.log("chromium", b.version());
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const on = (p, url, opts) =>
  p.evaluate(
    async ([url, opts]) => {
      const t = (ms, why) =>
        new Promise((_, no) => setTimeout(() => no(new Error(why)), ms));
      try {
        const r = await navigator.serviceWorker.register(url, opts);
        const w = r.active ?? r.installing ?? r.waiting;
        if (w.state !== "activated")
          await Promise.race([
            new Promise((ok, no) =>
              w.addEventListener("statechange", () => {
                if (w.state === "activated") ok();
                if (w.state === "redundant") no(new Error("redundant"));
              }),
            ),
            t(2500, "never activated"),
          ]);
        const m = new MessageChannel();
        const said = new Promise(
          (ok) => (m.port1.onmessage = (e) => ok(e.data)),
        );
        r.active.postMessage({ zaet: "hello" }, [m.port2]);
        const hello = await Promise.race([
          said,
          t(1500, "the worker did not answer for the tunnel"),
        ]);
        if (!navigator.serviceWorker.controller)
          await Promise.race([
            new Promise((ok) =>
              navigator.serviceWorker.addEventListener("controllerchange", ok, {
                once: true,
              }),
            ),
            t(1500, "no controller"),
          ]);
        return hello;
      } catch (e) {
        return `${e.name}: ${e.message}`.slice(0, 190);
      }
    },
    [url, opts],
  );
const gets = (p) =>
  p.evaluate(async () => ({
    prefix: await fetch("/_zaet/desk/http/x").then((r) => r.text()),
    data: await fetch("/data").then((r) => r.text()),
  }));
const M = { type: "module" };
for (const [name, url, opts] of [
  ["a file of two lines", "/sw.js", M],
  ["the app's own worker, ours first", "/own-first.js", M],
  ["the app's own worker, ours last", "/own-last.js", M],
  ["the app's own worker, without ours", "/without.js", M],
  ["a file that is not there", "/none.js", M],
  ["importScripts of the module", "/classic.js", {}],
  [
    "a scope above the script's folder",
    "/zae-tunnel/service-worker.js",
    { type: "module", scope: "/" },
  ],
]) {
  const c = await b.newContext();
  const p = await c.newPage();
  await p.goto(O);
  console.log(
    `\n${name}\n   hello:`,
    JSON.stringify(await on(p, url, opts)),
    "\n   gets: ",
    JSON.stringify(await gets(p)),
  );
  await c.close();
}
console.log(
  "\na new release in the imported file alone, served with max-age=3600",
);
for (const [name, opts] of [
  ["default", M],
  ['updateViaCache: "none"', { type: "module", updateViaCache: "none" }],
]) {
  release = 1;
  asked = 0;
  const c = await b.newContext();
  const p = await c.newPage();
  await p.goto(O);
  await on(p, "/sw.js", opts);
  release = 2;
  await p.reload();
  await wait(800);
  await p.reload();
  await wait(800);
  console.log(
    `   ${name}:`.padEnd(30),
    (await gets(p)).prefix,
    `(the file was asked for ${asked} times)`,
  );
  await c.close();
}
{
  release = 1;
  const c = await b.newContext();
  const p = await c.newPage();
  await p.goto(O);
  await on(p, "/sw.js", M);
  const q = await c.newPage();
  await q.goto(O);
  console.log(
    "\nregistered again by a second tab:",
    JSON.stringify(await on(q, "/sw.js", M)),
    "| registrations:",
    await q.evaluate(
      async () => (await navigator.serviceWorker.getRegistrations()).length,
    ),
  );
  await c.close();
}
await b.close();
server.closeAllConnections();
server.close();
