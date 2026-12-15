// PROTOTYPE, throwaway: what a document gets that a service worker answers with a CSP sandbox header.
import http from "node:http";
import { chromium } from "playwright-core";
const log = [];
const DOC = (extra = "") => `<!doctype html><meta charset=utf-8><title>device</title><body>device
<img id=i src="img.svg?from=tag"><a id=l href="next.html">next</a>
<form id=f method=post action="post.html"><input name=a value=b></form>${extra}
<script>
const t=(f)=>{try{const v=f();return v===undefined?"undefined":String(v).slice(0,60)}catch(e){return "THROWS "+e.name}};
(async()=>{
 const r={url:location.href,origin:self.origin,
  parent: parent===self?"(top)":t(()=>parent.document.title),
  opener: opener?t(()=>opener.document.title):"(none)",
  session:t(()=>sessionStorage.getItem("k")),local:t(()=>localStorage.getItem("k")),cookie:t(()=>document.cookie),
  controller:t(()=>navigator.serviceWorker.controller&&navigator.serviceWorker.controller.scriptURL)};
 const reg=async(f)=>{try{return String(await f()).slice(0,60)}catch(e){return "REJECTS "+e.name}};
 r.registration=await reg(async()=>(await navigator.serviceWorker.getRegistration()).scope);
 r.idb=await reg(()=>new Promise((ok,no)=>{const q=indexedDB.open("x");q.onsuccess=()=>ok("open");q.onerror=()=>no(q.error)}));
 r.caches=await reg(async()=>(await caches.keys()).length);
 r.shared=await reg(()=>new Promise((ok,no)=>{const w=new SharedWorker("/shared.js");w.port.onmessage=(e)=>ok(e.data);w.onerror=()=>no(new Error("failed"));setTimeout(()=>no({name:"timeout"}),1500)}));
 r.bc=await reg(()=>new Promise((ok,no)=>{const c=new BroadcastChannel("app");c.onmessage=(e)=>ok(e.data);c.postMessage("hi");setTimeout(()=>no({name:"silence"}),700)}));
 r.img=await reg(()=>{const i=document.getElementById("i");return i.complete?(i.naturalWidth?"loaded":"broken"):new Promise((ok)=>{i.onload=()=>ok("loaded");i.onerror=()=>ok("broken")})});
 r.fetchPrefix=await reg(async()=>(await fetch("data.txt?from=fetch")).text());
 r.fetchApp=await reg(async()=>(await fetch("/api?from=device",{credentials:"include"})).text());
 r.postApp=await reg(async()=>(await fetch("/api?from=device-post",{method:"POST",mode:"no-cors",credentials:"include"})).type);
 await fetch("/report",{method:"POST",mode:"no-cors",body:JSON.stringify(r)});
 (parent!==self?parent:opener||self).postMessage({done:1},"*");
})();
</script>`;
const SW = `
const DOC=${JSON.stringify("__DOC__")};
addEventListener("install",()=>skipWaiting());addEventListener("activate",(e)=>e.waitUntil(clients.claim()));
addEventListener("fetch",(e)=>{const u=new URL(e.request.url);
 if(!u.pathname.startsWith("/_zaet/"))return;
 const h={"content-type":"text/html"};
 if(u.pathname.includes("/boxed/"))h["content-security-policy"]="sandbox allow-scripts allow-forms";
 if(u.pathname.includes("/boxedsame/"))h["content-security-policy"]="sandbox allow-scripts allow-forms allow-same-origin";
 if(u.pathname.includes("/noscript/"))h["content-security-policy"]="sandbox";
 fetch("/swlog?"+encodeURIComponent(e.request.mode+" "+e.request.destination+" "+e.request.method+" "+u.pathname+u.search));
 if(e.request.mode==="navigate"&&u.pathname.endsWith(".svg")){h["content-type"]="image/svg+xml";return e.respondWith(new Response('<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><script>fetch("/report",{method:"POST",mode:"no-cors",body:JSON.stringify({svg:self.origin,local:(()=>{try{return localStorage.getItem("k")}catch(e){return "THROWS "+e.name}})()})})</script></svg>',{headers:h}))}
 if(u.pathname.endsWith(".svg")){h["content-type"]="image/svg+xml";return e.respondWith(new Response('<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"/>',{headers:h}))}
 if(u.pathname.endsWith(".txt"))return e.respondWith(new Response("through the worker"));
 if(u.pathname.endsWith("next.html")||u.pathname.endsWith("post.html"))return e.respondWith(new Response("<script>fetch('/report',{method:'POST',mode:'no-cors',body:JSON.stringify({arrived:location.pathname,origin:self.origin})})</script>",{headers:h}));
 e.respondWith((async()=>new Response(await(await fetch("/doc")).text(),{headers:h}))());
});`.replace('const DOC="__DOC__";\n', "");
const reports = [];
const server = http.createServer((q, s) => {
  const u = new URL(q.url, "http://x"); let b = "";
  q.on("data", (d) => (b += d)); q.on("end", () => {
    if (u.pathname === "/report") { reports.push(JSON.parse(b)); return s.end(); }
    if (u.pathname === "/swlog") { log.push("worker  " + decodeURIComponent(u.search.slice(1))); return s.end(); }
    if (u.pathname !== "/favicon.ico" && !["/", "/doc", "/sw.js", "/shared.js"].includes(u.pathname)) log.push(`server  ${q.method} ${u.pathname}${u.search} cookie=[${q.headers.cookie ?? ""}] origin=${q.headers.origin ?? "-"}`);
    if (u.pathname === "/doc") return s.end(DOC());
    if (u.pathname === "/sw.js") return s.writeHead(200, { "content-type": "text/javascript" }).end(SW);
    if (u.pathname === "/shared.js") return s.writeHead(200, { "content-type": "text/javascript" }).end(`onconnect=(e)=>e.ports[0].postMessage("connected")`);
    if (u.pathname === "/") return s.writeHead(200, { "content-type": "text/html", "set-cookie": ["strict=1; SameSite=Strict; HttpOnly", "lax=1; SameSite=Lax; HttpOnly"] }).end(`<!doctype html><title>the app</title><script>sessionStorage.setItem("k","app-session");localStorage.setItem("k","app-local");document.cookie="js=1";const c=new BroadcastChannel("app");c.onmessage=()=>c.postMessage("the app answers");navigator.serviceWorker.register("/sw.js")</script>`);
    if (u.pathname === "/api") return s.end("app data");
    s.writeHead(404).end("the page's own server");
  });
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const O = `http://127.0.0.1:${server.address().port}`;
const full = process.argv[2] === "full";
const b = await chromium.launch(full ? { channel: "chromium", headless: true } : {});
console.log("chromium", b.version(), full ? "full" : "shell");
const ctx = await b.newContext(); const p = await ctx.newPage();
await p.goto(O); await p.waitForFunction(() => navigator.serviceWorker.controller);
const show = (name) => { console.log("\n## " + name); for (const r of reports.splice(0)) console.log(JSON.stringify(r, null, 1).replaceAll(O, "O")); for (const l of log.splice(0)) console.log("   " + l.replaceAll(O, "O")); };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const frame = async (path, attr) => { await p.evaluate(([u, a]) => { document.querySelector("iframe")?.remove(); const f = document.createElement("iframe"); if (a !== null) f.setAttribute("sandbox", a); f.src = u; document.body.append(f); }, [path, attr ?? null]); await wait(4500); };
for (const k of ["open", "boxed", "boxedsame"]) { await frame(`/_zaet/${k}/http/a.html`); show(`frame, worker's header: ${k}`); }
await frame("/_zaet/noscript/http/a.html"); show("frame, sandbox with nothing allowed");
await frame("/_zaet/boxed/http/a.html"); show("(again, boxed)"); 
let f = p.frames().find((x) => x.url().includes("/boxed/")); await f.click("#l"); await wait(800); show("boxed frame: link to a relative page");
await frame("/_zaet/boxed/http/a.html"); reports.splice(0); log.splice(0); f = p.frames().find((x) => x.url().includes("/boxed/")); await f.evaluate(() => document.getElementById("f").submit()); await wait(800); show("boxed frame: form post");
await frame("/_zaet/boxed/http/a.html"); reports.splice(0); log.splice(0); f = p.frames().find((x) => x.url().includes("/boxed/")); console.log("\nboxed sets top:", await f.evaluate(() => { try { top.location = "/gone"; return "no throw" } catch (e) { return e.name } })); await wait(500); console.log("top is", p.url().replace(O, "O"), "| popup:", await f.evaluate(() => String(window.open("/")))); log.splice(0);
for (const k of ["open", "boxed"]) { const q = await ctx.newPage(); await q.goto(`${O}/_zaet/${k}/http/a.html`); await wait(4500); show(`opened by itself in a tab: ${k}`); await q.goto(`${O}/_zaet/${k}/http/pic.svg`); await wait(600); show(`an SVG opened in a tab: ${k}`); await q.close(); }
await b.close(); server.closeAllConnections(); server.close();
