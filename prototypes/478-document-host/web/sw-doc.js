// PROTOTYPE. The worker at the document host (ADR-0004-007). One of the two files of ours.
// MODE y : the service is at the root of the host (the worker sends the path as it is)
// MODE x : the same path as at the app (/_zaet/<tunnel>/<service>/...), and only that
// GUARD 1: a navigation is answered only if its referrer is this origin or the app (the wrapper, or a reload of what it framed)
// These three are written into the file when the app's author serves it. They are NOT read from the URL: the relay can be
// framed by any page at this host, and a page that chose the URL could turn the guard off. (the fix proposed for point 5)
const VERSION = "__VERSION__";
const MODE = "__MODE__", GUARD = "__GUARD__" === "1", APP = "__APP__";
let port = null, seq = 1, portWaiter = null, expect = null; const pending = new Map();
const ev = (o) => fetch("/_zaet-host/event", { method: "POST", body: JSON.stringify({ who: "docsw", ...o }) }).catch(() => {});
addEventListener("install", () => skipWaiting());
addEventListener("activate", (e) => e.waitUntil(clients.claim()));
addEventListener("message", (e) => {
  const d = e.data;
  if (d?.type === "port" && e.ports[0]) { port = e.ports[0]; port.onmessage = (m) => { const w = pending.get(m.data.id); if (w) { pending.delete(m.data.id); w(m.data); } }; portWaiter?.(); }
  if (d?.type === "expect") { expect = { path: d.path, kept: d.kept, t: Date.now() }; e.ports[0]?.postMessage("ok"); }
  if (d?.type === "version") e.source.postMessage({ type: "version", version: VERSION });
});
async function getPort() {
  if (port) return;
  const p = new Promise((r, j) => { portWaiter = r; setTimeout(() => j(new Error("no port")), 3000); });
  for (const c of await clients.matchAll({ type: "window", includeUncontrolled: true })) c.postMessage({ type: "need-port" });
  await p;
}
const ask = (msg) => { const id = seq++; return new Promise((res, rej) => { pending.set(id, res); setTimeout(() => { if (pending.delete(id)) { port = null; rej(new Error("session did not answer")); } }, 8000); port.postMessage({ id, ...msg }); }); };
const text = (code, s) => new Response(s, { status: code, headers: { "content-type": "text/plain", "cache-control": "no-store" } });
addEventListener("fetch", (e) => {
  const u = new URL(e.request.url);
  if (u.origin !== location.origin || u.pathname.startsWith("/_zaet-host/")) return;
  if (MODE === "x" && !u.pathname.startsWith("/_zaet/")) return; // outside the prefix: the host's own server (a 404 there)
  e.respondWith(handle(e.request, u).catch((x) => text(504, "document host worker: " + x.message)));
});
async function handle(req, u) {
  const nav = req.mode === "navigate"; let kept = null;
  if (nav) {
    const refOrigin = req.referrer ? new URL(req.referrer).origin : "";
    const firstFromWrapper = expect && expect.path === u.pathname + u.search && Date.now() - expect.t < 10000;
    if (GUARD && !(refOrigin === location.origin || refOrigin === APP)) { ev({ ev: "docsw-refused-navigation", url: u.pathname, referrer: req.referrer }); return text(403, "refused: this navigation was not started by this document or by the app's wrapper"); }
    if (firstFromWrapper) { kept = expect.kept; expect = null; }
  }
  if ("__CHECK__" === "1" && nav && req.method !== "GET" && req.headers.get("origin") !== location.origin) return text(403, "refused: a form from another origin"); // ADR-0004-004 decision 3, here too
  await getPort();
  const body = req.method === "GET" || req.method === "HEAD" ? undefined : await req.arrayBuffer();
  const m = await ask({ url: u.pathname + u.search, method: req.method, headers: { "content-type": req.headers.get("content-type") || "" }, body, kept });
  if (m.error) return text(502, m.error);
  const h = new Headers();
  for (const [k, v] of Object.entries(m.headers || {})) { if (/^(set-cookie|content-length|content-encoding|transfer-encoding|connection)$/i.test(k)) continue; try { h.set(k, v); } catch {} }
  if (m.status >= 300 && m.status < 400 && h.has("location")) {
    const loc = h.get("location");
    if (MODE === "x" && loc.startsWith("/")) { const p = u.pathname.split("/"); h.set("location", `/_zaet/${p[2]}/${p[3]}${loc}`); } // decision 4, as at the app
    return new Response(null, { status: m.status, headers: h });
  }
  h.set("cache-control", "no-store");
  return new Response([204, 304].includes(m.status) ? null : (m.stream ?? m.body ?? null), { status: m.status, headers: h });
}
