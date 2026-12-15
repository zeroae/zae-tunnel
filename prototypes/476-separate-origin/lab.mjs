// PROTOTYPE, throwaway. A page at one origin ("the app", A) shows a device's pages at a second origin (D), through
// a service worker at D. The bytes come from a SharedWorker at A (a stand-in for the shared session), over
// MessagePorts handed across the origins. There is no tunnel: the "device" is a table in the SharedWorker.
import http from "node:http";
import { chromium } from "playwright-core";

export const DISABLED = ["AvoidUnnecessaryBeforeUnloadCheckSync","DestroyProfileOnBrowserClose","HttpsUpgrades","HttpsFirstBalancedModeAutoEnable","LensOverlay","MediaRouter","PaintHolding","AvoidCorsURLLoaderRestartOnRedirect","TcpPortRandomizationWin","OptimizationHints","NetworkTimeServiceQuerying","AimEnabled","PreconnectToSearch","msForceBrowserSignIn","msEdgeUpdateLaunchServicesPreferredVersion"];
const PW_DISABLED = "--disable-features=" + ["AvoidUnnecessaryBeforeUnloadCheckSync","DestroyProfileOnBrowserClose","HttpsUpgrades","HttpsFirstBalancedModeAutoEnable","LensOverlay","MediaRouter","PaintHolding","ThirdPartyStoragePartitioning","AvoidCorsURLLoaderRestartOnRedirect","TcpPortRandomizationWin","OptimizationHints","NetworkTimeServiceQuerying","AimEnabled","PreconnectToSearch","msForceBrowserSignIn","msEdgeUpdateLaunchServicesPreferredVersion"].join(",");

export async function launch(extra = []) {
  // Playwright turns ThirdPartyStoragePartitioning off; here it stays on, as in a user's Chromium.
  return chromium.launch({ channel: "chromium", headless: true, ignoreDefaultArgs: [PW_DISABLED, ...(process.env.POPUP_BLOCKING ? ["--disable-popup-blocking"] : [])], args: ["--disable-features=" + DISABLED.join(","), ...extra] });
}

// ---------------------------------------------------------------- what the device serves (inside the SharedWorker)
const DEVICE = {
  "/_zaet/desk/http/index.html": ["text/html", `<!doctype html><title>device index</title><link rel=stylesheet href="./style.css"><body><p id=p>hello</p><script src="./app.js"></script><img id=img src="./pic.svg">`],
  "/_zaet/desk/http/style.css": ["text/css", `#p{color:rgb(1,2,3)}`],
  "/_zaet/desk/http/app.js": ["text/javascript", `document.title="app.js ran";window.APP_RAN=true`],
  "/_zaet/desk/http/pic.svg": ["image/svg+xml", `<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>`],
  "/_zaet/other/http/secret.txt": ["text/plain", `OTHER-TUNNELS-SECRET`],
};

const SHARED_JS = `
// SharedWorker at A: the stand-in for the shared session. A page hands it ports; each port carries requests from the worker at D.
const ports = new Set(); let posted = 0, connects = 0;
const DEVICE = ${JSON.stringify(DEVICE)};
onconnect = (e) => { const c = e.ports[0]; connects++;
  c.onmessage = (m) => { const d = m.data;
    if (d.type === "stats") return c.postMessage({ type: "stats", connects, posted, ports: ports.size });
    if (d.type === "serve" && m.ports[0]) { const p = m.ports[0]; ports.add(p); p.onmessage = (r) => serve(p, r.data, d.only); return c.postMessage({ type: "serving" }); } }; };
function serve(p, r, only) {
  const path = new URL(r.url).pathname;
  if (only && !path.startsWith(only)) return p.postMessage({ id: r.id, status: 403, headers: { "content-type": "text/plain" }, body: "this port is for " + only });
  const hit = DEVICE[path];
  if (path.endsWith("/stream.bin")) { const n = +new URL(r.url).searchParams.get("n") || 30; let i = 0;
    const s = new ReadableStream({ async pull(c) { await new Promise((z) => setTimeout(z, 50)); if (i >= n) return c.close(); c.enqueue(new Uint8Array(1024).fill(i % 256)); i++; posted++; } });
    return p.postMessage({ id: r.id, status: 200, headers: { "content-type": "application/octet-stream" }, stream: s }, [s]); }
  if (!hit) return p.postMessage({ id: r.id, status: 404, headers: { "content-type": "text/plain" }, body: "not found" });
  p.postMessage({ id: r.id, status: 200, headers: { "content-type": hit[0] }, body: hit[1] });
}`;

// ---------------------------------------------------------------- the worker at D
const SW_JS = (confine, strict) => `
let port = null, next = 1; const waiting = new Map(); const ID = (async () => { const c = await caches.open("id"); let r = await c.match("/id"); if (r) return r.text(); const v = Math.random().toString(36).slice(2); await c.put("/id", new Response(v)); return v; })();
const log = (s) => fetch("/swlog", { method: "POST", body: s }).catch(() => {});
addEventListener("install", () => skipWaiting()); addEventListener("activate", (e) => e.waitUntil(clients.claim()));
addEventListener("message", async (e) => { const d = e.data;
  if (d.type === "port" && e.ports[0]) { port = e.ports[0]; port.onmessage = (m) => { const w = waiting.get(m.data.id); if (w) { waiting.delete(m.data.id); w(m.data); } }; waiting.get("port")?.(); }
  if (d.type === "id") e.source.postMessage({ type: "id", id: await ID }); });
async function getPort() { if (port) return port;
  const ps = new Promise((r, j) => { waiting.set("port", r); setTimeout(() => j(new Error("no port")), 4000); });
  for (const c of await clients.matchAll({ type: "window", includeUncontrolled: true })) c.postMessage({ type: "need-port" });
  await ps; return port; }
addEventListener("fetch", (e) => { const u = new URL(e.request.url); if (!u.pathname.startsWith("/_zaet/")) return; ${strict ? `if (u.origin !== location.origin) return;` : ""}
  e.respondWith((async () => { log("SW " + e.request.method + " " + e.request.destination + " " + u.pathname + u.search);
    let p; try { p = await getPort(); } catch (x) { return new Response("no port: the worker has no session", { status: 504 }); }
    const id = next++; const reply = new Promise((r) => waiting.set(id, r));
    p.postMessage({ id, url: e.request.url, method: e.request.method });
    const m = await Promise.race([reply, new Promise((r) => setTimeout(() => r(null), 5000))]);
    if (!m) { port = null; return new Response("session did not answer", { status: 504 }); }
    const h = new Headers(m.headers); ${confine ? `if (e.request.mode === "navigate") h.set("content-security-policy", "sandbox allow-scripts");` : ""}
    return new Response(m.stream ?? m.body, { status: m.status, headers: h }); })()); });`;

// ---------------------------------------------------------------- pages
const RELAY = `<!doctype html><title>relay</title><script>
// At D, beside the device's pages: registers the worker, hands it the port the app gave, asks the app for another when the worker asks.
const sw = navigator.serviceWorker;
const ready = (async () => { await sw.register("/sw.js"); await sw.ready; if (!sw.controller) await new Promise((r) => sw.addEventListener("controllerchange", r, { once: true })); })();
async function give(port) { await ready; sw.controller.postMessage({ type: "port" }, [port]); }
addEventListener("message", (e) => { if (e.data?.type === "port" && e.ports[0]) give(e.ports[0]).then(() => parent.postMessage({ type: "relay-gave" }, "*")); });
sw.addEventListener("message", (e) => { if (e.data?.type === "need-port") parent.postMessage({ type: "need-port" }, "*"); });
ready.then(() => parent.postMessage({ type: "relay-ready" }, "*"));
</script>`;

// A bootstrap that the server of D answers with for a URL under the prefix when nothing controls the frame yet.
const BOOT = `<!doctype html><title>boot</title><script>
navigator.serviceWorker.register("/sw.js").then(() => navigator.serviceWorker.ready).then(() => { if (navigator.serviceWorker.controller) location.reload(); else navigator.serviceWorker.addEventListener("controllerchange", () => location.reload()); });
</script>booting`;

const APP = `<!doctype html><title>the app</title><body><script>
const D = new URLSearchParams(location.search).get("d"), ONLY = new URLSearchParams(location.search).get("only");
const shared = new SharedWorker("/shared.js"); shared.port.start();
window.stats = () => new Promise((r) => { shared.port.addEventListener("message", function f(e) { if (e.data.type === "stats") { shared.port.removeEventListener("message", f); r(e.data); } }); shared.port.postMessage({ type: "stats" }); });
let relay;
window.answered = 0;
async function hand() { const mc = new MessageChannel(); shared.port.postMessage({ type: "serve", only: ONLY }, [mc.port1]); relay.contentWindow.postMessage({ type: "port" }, D, [mc.port2]); }
addEventListener("message", (e) => { if (e.source !== relay?.contentWindow) return; if (e.data.type === "need-port") { window.answered++; hand(); } });
window.start = (path = "/relay.html") => new Promise((res) => { relay = document.createElement("iframe"); relay.id = "relay"; relay.style.display = "none"; relay.src = D + path;
  addEventListener("message", function f(e) { if (e.data?.type === "relay-ready") { removeEventListener("message", f); hand(); addEventListener("message", function g(e) { if (e.data?.type === "relay-gave") { removeEventListener("message", g); res(); } }); } }); document.body.append(relay); });
window.frame = (src, extra = "") => { const f = document.createElement("iframe"); f.id = "dev"; f.src = D + src; if (extra) f.setAttribute("sandbox", extra); document.body.append(f); return f; };
</script>`;

export function startServer({ confine = false, strict = false } = {}) {
  const log = []; const cookiesSeen = [];
  const s = http.createServer((q, r) => { let b = ""; q.on("data", (d) => (b += d)); q.on("end", () => {
    const host = (q.headers.host || "").split(":")[0]; const u = new URL(q.url, "http://x"); const isApp = host === "a.localhost";
    const send = (code, type, body, h = {}) => r.writeHead(code, { "content-type": type, "cache-control": "no-store", ...h }).end(body);
    if (u.pathname === "/swlog") { log.push(b); return send(200, "text/plain", ""); }
    if (u.pathname === "/cookies") { cookiesSeen.push({ host, path: q.url, method: q.method, cookie: q.headers.cookie ?? null, site: q.headers["sec-fetch-site"] ?? null, origin: q.headers.origin ?? null }); return send(200, "text/plain", "ok", { "access-control-allow-origin": "*" }); }
    if (isApp) {
      if (u.pathname === "/" ) return send(200, "text/html", APP, { "set-cookie": ["sid_strict=S; Path=/; HttpOnly; SameSite=Strict", "sid_lax=L; Path=/; HttpOnly; SameSite=Lax", "sid_domain=Dm; Path=/; Domain=a.localhost; SameSite=Lax"] });
      if (u.pathname === "/shared.js") return send(200, "text/javascript", SHARED_JS);
      log.push("APP-SERVER " + q.method + " " + q.url); return send(404, "text/plain", "app 404");
    }
    // a host of the device origin
    if (u.pathname === "/sw.js") return send(200, "text/javascript", SW_JS(confine, strict), { "service-worker-allowed": "/" });
    if (u.pathname === "/relay.html") return send(200, "text/html", RELAY);
    if (u.pathname === "/tab.html") return send(200, "text/html", `<!doctype html><title>tab</title><script>navigator.serviceWorker.register("/sw.js").then(()=>navigator.serviceWorker.ready).then(()=>{document.title="registered"})</script>`);
    if (u.pathname.startsWith("/_zaet/")) { log.push("D-SERVER " + host + " " + q.method + " " + q.url + " site=" + (q.headers["sec-fetch-site"] ?? "") + " dest=" + (q.headers["sec-fetch-dest"] ?? "")); return send(200, "text/html", BOOT); }
    log.push("D-SERVER-OTHER " + q.method + " " + q.url); send(404, "text/plain", "d 404"); }); });
  return new Promise((res) => s.listen(0, "127.0.0.1", () => res({ port: s.address().port, log, cookiesSeen, close: () => { s.closeAllConnections(); s.close(); } })));
}
export const wait = (ms) => new Promise((r) => setTimeout(r, ms));
export const HOSTS = { sub: "dev.a.localhost", site: "b.localhost" };
