// PROTOTYPE. The app's service worker (ADR-0004-001/004/006/007), reduced to what the question needs.
// Config is in the script URL (?cfg=<json>), since the worker has no memory: {broker, docs, trusted, noDocs, decide, guard, ...}
const cfg = JSON.parse(new URL(self.location.href).searchParams.get("cfg") || "{}");
const PREFIX = "/_zaet/";
let port = null, seq = 1, portWaiter = null; const pending = new Map();
const ev = (o) => fetch("/__event", { method: "POST", body: JSON.stringify({ who: "appsw", ...o }) }).catch(() => {});
addEventListener("install", () => skipWaiting());
addEventListener("activate", (e) => e.waitUntil(clients.claim()));
addEventListener("message", (e) => {
  if (e.data?.type === "port" && e.ports[0]) { port = e.ports[0]; port.onmessage = (m) => { const w = pending.get(m.data.id); if (w) { pending.delete(m.data.id); w(m.data); } }; portWaiter?.(); }
});
async function getPort() { // neither worker can reach the other: ask a page of ours (ADR-0004-003 decision 5)
  if (port) return;
  const p = new Promise((r, j) => { portWaiter = r; setTimeout(() => j(new Error("no page of the app answered with a port")), cfg.portWait || 3000); });
  for (const c of await clients.matchAll({ type: "window", includeUncontrolled: true })) c.postMessage({ type: "need-port" });
  await p;
}
function ask(msg) {
  const id = seq++;
  return new Promise((res, rej) => { pending.set(id, res); setTimeout(() => { if (pending.delete(id)) { port = null; rej(new Error("session did not answer")); } }, 8000); port.postMessage({ id, ...msg }); });
}
const isDoc = (h) => /^(text\/html|application\/xhtml\+xml|image\/svg\+xml)/i.test(h["content-type"] || "");
const text = (code, s) => new Response(s, { status: code, headers: { "content-type": "text/plain", "cache-control": "no-store" } });
const docsRe = cfg.docs && new RegExp("^" + cfg.docs.replace(/[.]/g, "\\.").replace("*", "[a-z2-7]+") + "/?");

addEventListener("fetch", (e) => {
  const u = new URL(e.request.url);
  if (u.origin !== location.origin || !u.pathname.startsWith(PREFIX)) return;
  e.respondWith(handle(e.request, u, e.clientId).catch((x) => text(504, "tunnel: " + x.message)));
});

async function personOf(id) { // the frame's embedding page says who it is signed in as (what a request "of the app's page" can use, ADR-0004-005 decision 5)
  if (!id) return null; const c = await clients.get(id); if (!c) return null;
  return new Promise((res) => { const mc = new MessageChannel(); mc.port1.onmessage = (m) => res(m.data.person || null); setTimeout(() => res(null), 500); c.postMessage({ type: "who" }, [mc.port2]); });
}
async function handle(req, u, clientId) {
  const parts = u.pathname.slice(PREFIX.length).split("/"); const [tunnel, service] = parts;
  if (!service) return text(404, "no service");
  if (parts.length === 2) return Response.redirect(u.pathname + "/" + u.search, 308); // decision 5
  const nav = req.mode === "navigate"; const key = `${tunnel}/${service}`;
  const trusted = (cfg.trusted || []).some((t) => t === key || t === "*/" + service);
  const toHost = nav && cfg.docs && !trusted && !(cfg.noDocs || []).includes(key);
  // the fix proposed for the hole of point 5: a navigation under the prefix that a document at the document host started is refused
  if (nav && cfg.guard && docsRe && docsRe.test(req.referrer || "")) { ev({ ev: "appsw-refused-navigation-from-doc-host", url: u.pathname, referrer: req.referrer }); return text(403, "refused: a document from a device may not navigate to the app's own URLs"); }
  if (nav && req.method !== "GET") { // ADR-0004-004 decision 3: what does the worker see of who sent a form?
    const o = req.headers.get("origin"); ev({ ev: "appsw-form-navigation", method: req.method, originHeader: o, referrer: req.referrer, url: u.pathname });
    if ((cfg.guard || cfg.d3 || cfg.check) && (o !== null ? o !== location.origin : new URL(req.referrer || "http://x").origin !== location.origin)) return text(403, "refused: a form from another origin");
  }
  await getPort();
  const body = req.method === "GET" || req.method === "HEAD" ? undefined : await req.arrayBuffer();
  const msg = { op: "req", url: u.pathname + u.search, method: req.method, headers: { "content-type": req.headers.get("content-type") || "" }, body, docs: cfg.docs };
  const t0 = Date.now(); const person = null; if (toHost) ev({ ev: "appsw-who", clientId: clientId || "(empty)" }); // event.clientId of a navigation is empty
  if (!toHost) { const m = await ask(msg); ev({ ev: "appsw-direct", url: u.pathname, nav, trusted, type: m.headers?.["content-type"] }); return answer(m, nav && !trusted, tunnel, service); }
  if (cfg.decide === "shared") { // one message: the SharedWorker keeps an HTML or SVG answer by itself
    const m = await ask({ ...msg, keepHtml: true });
    if (m.kept) { ev({ ev: "appsw-to-document-host", url: u.pathname, decide: "shared", ms: Date.now() - t0 }); return wrapper(m.kept, m.status, person); }
    return answer(m, true, tunnel, service);
  }
  const m = await ask({ ...msg, hold: true });                 // 1. the head only
  if (!m.held) { ev({ ev: "appsw-confined-direct", url: u.pathname, why: m.hostDown ? "document host remembered as failed" : m.confinedFromKept ? "document host failed just now, kept answer" : "other" }); return answer(m, true, tunnel, service); }
  const doc = isDoc(m.headers) && m.status < 300;
  if (!doc) { const s = await ask({ op: "stream", ref: m.held }); ev({ ev: "appsw-confined-direct", url: u.pathname, why: "not HTML or SVG: " + m.headers["content-type"] }); return answer({ ...s, status: m.status, headers: m.headers }, true, tunnel, service); }
  if (cfg.decide === "twice") { await ask({ op: "drop", ref: m.held }); ev({ ev: "appsw-to-document-host", url: u.pathname, decide: "twice", ms: Date.now() - t0 }); return wrapper(null, m.status, person); }
  const k = await ask({ op: "keep", ref: m.held });             // 2. keep it, under a one-time id
  ev({ ev: "appsw-to-document-host", url: u.pathname, decide: "worker", ms: Date.now() - t0 });
  return wrapper(k.kept, m.status, person);
}

function answer(m, confine, tunnel, service) {
  if (m.error) return text(502, m.error);
  const h = new Headers();
  for (const [k, v] of Object.entries(m.headers || {})) { if (/^(set-cookie|content-length|content-encoding|transfer-encoding|connection)$/i.test(k)) continue; try { h.set(k, v); } catch {} }
  if (m.status >= 300 && m.status < 400 && h.has("location")) { // decision 4: a Location at the service goes back under the prefix
    const loc = h.get("location"); if (loc.startsWith("/")) h.set("location", PREFIX + tunnel + "/" + service + loc);
    return new Response(null, { status: m.status, headers: h });
  }
  if (confine) h.set("content-security-policy", "sandbox allow-scripts"); // decision 1 of ADR-0004-004
  h.set("cache-control", "no-store");
  return new Response([204, 304].includes(m.status) ? null : (m.stream ?? m.body ?? null), { status: m.status, headers: h });
}

// ---- the small page of ours that frames the document (ADR-0004-007 decision 3)
function wrapper(kept, status, person) {
  const c = { broker: cfg.broker, docs: cfg.docs, pathMode: cfg.pathMode || "y", guard: cfg.guard ? 1 : 0, check: !!cfg.check, kept, status, timeout: cfg.timeout ?? 3000, grace: cfg.grace ?? 400, remember: !!cfg.remember, rememberMs: cfg.rememberMs ?? 60000, useParent: !!cfg.useParent, sandbox: cfg.sandbox ?? "allow-scripts allow-same-origin allow-forms" };
  return new Response(`<!doctype html><meta charset=utf-8><title>document</title>
<style>html,body{margin:0;height:100%;background:#fff}iframe{border:0;width:100%;height:100%;display:block}#relay{position:absolute;width:0;height:0}</style>
<iframe id=report sandbox="${c.sandbox}" title=document></iframe><iframe id=relay></iframe>
<script>(${wrapperMain.toString()})(${JSON.stringify(c)})</script>`, { status: 200, headers: { "content-type": "text/html; charset=utf-8", "cache-control": "no-store" } });
}

// This function is the wrapper's code. It runs at the app's origin, in a frame or a tab, and reads the service from its own URL.
async function wrapperMain(c) {
  const t0 = performance.now(); const state = (window.__state = { phase: "start", log: [], ignored: [] });
  const log = (o) => { const e = { t: Math.round(performance.now() - t0), ...o }; state.log.push(e); fetch("/__event", { method: "POST", body: JSON.stringify({ who: "wrapper", ...o }) }).catch(() => {}); };
  const m = location.pathname.match(/^\/_zaet\/([^/]+)\/([^/]+)(\/.*)?$/); const [, tunnel, service, rest = "/"] = m;
  const report = document.getElementById("report"), relay = document.getElementById("relay");
  const shared = new SharedWorker("/shared.js"); shared.port.start();
  let n = 0; const calls = new Map();
  shared.port.addEventListener("message", (e) => { const w = calls.get(e.data.id); if (w) { calls.delete(e.data.id); w(e.data); } });
  const call = (msg, ports = []) => new Promise((r) => { const id = ++n; calls.set(id, r); shared.port.postMessage({ ...msg, id }, ports); });
  window.__call = call;
  const b32 = (buf) => { const A = "abcdefghijklmnopqrstuvwxyz234567"; let bits = 0, v = 0, out = ""; for (const b of buf) { v = (v << 8) | b; bits += 8; while (bits >= 5) { out += A[(v >>> (bits - 5)) & 31]; bits -= 5; } } if (bits) out += A[(v << (5 - bits)) & 31]; return out; };
  // the worker at the app asks a page for a port too; a wrapper is a page of the app
  navigator.serviceWorker?.addEventListener("message", (e) => { if (e.data?.type === "need-port") { const mc = new MessageChannel(); shared.port.postMessage({ type: "serve-worker" }, [mc.port1]); navigator.serviceWorker.controller.postMessage({ type: "port" }, [mc.port2]); log({ ev: "gave-the-app-worker-a-port" }); } });

  // 1. who is the person? A request that leads to no tab uses the one person signed in over all tabs.
  let who = null; // a wrapper in a frame can ask the page that embeds it (same origin); a wrapper in a tab has nobody to ask
  if (c.useParent && parent !== window) who = await new Promise((res) => { const f = (e) => { if (e.source === parent && e.origin === location.origin && e.data?.type === "who-is") { removeEventListener("message", f); res(e.data.person ? { person: e.data.person, fromTheEmbeddingPage: true } : null); } }; addEventListener("message", f); parent.postMessage({ type: "who" }, location.origin); setTimeout(() => res(null), 400); });
  who ||= await call({ type: "whoami" });
  if (!who.person) { state.phase = "sign-in needed"; log({ ev: "no-person", people: who.people }); document.body.append("sign-in needed (" + who.people + " people are signed in)"); return; }
  state.person = who.person;
  const h32 = async (...p) => b32(new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(p.join("\n")))));
  const inner = await h32(c.broker, who.person, tunnel, service); const name = c.check ? await h32(location.origin, inner) : inner;
  const host = c.docs.replace("*", name); const hostOrigin = new URL(host).origin;
  state.name = name; state.host = host;
  const docPath = (c.pathMode === "x" ? location.pathname : rest) + location.search;

  // 2. the relay, at the document host
  const waitFor = (type) => new Promise((res) => { const f = (e) => { if (e.source === relay.contentWindow && e.origin === hostOrigin && e.data?.type === type) { removeEventListener("message", f); res(e.data); } }; addEventListener("message", f); });
  // every message is checked against the relay window and its origin; anything else is ignored and counted
  addEventListener("message", (e) => {
    if (e.source === relay.contentWindow && e.origin === hostOrigin) { if (e.data?.type === "need-port") { log({ ev: "gave-the-relay-a-new-port" }); give(); } return; }
    state.ignored.push({ origin: e.origin, fromReport: e.source === report.contentWindow, type: e.data?.type });
  });
  const give = async () => { const mc = new MessageChannel(); await call({ type: "serve-doc", tunnel, service, mode: c.pathMode }, [mc.port1]); relay.contentWindow.postMessage({ type: "port", inner }, hostOrigin, [mc.port2]); };

  const tStart = performance.now(); state.phase = "relay";
  const outcome = await new Promise((res) => {
    let done = false; const end = (o) => { if (!done) { done = true; res({ ...o, ms: Math.round(performance.now() - tStart) }); } };
    waitFor("relay-ready").then(() => end({ ok: true })); waitFor("relay-failed").then((d) => end({ ok: false, reason: "relay says: " + d.reason }));
    relay.addEventListener("load", () => setTimeout(() => end({ ok: false, reason: "the relay frame loaded and nothing answered" }), c.grace));
    setTimeout(() => end({ ok: false, reason: "no answer after " + c.timeout + " ms" }), c.timeout);
    relay.src = host + "/_zaet-host/relay.html";
  });
  log({ ev: "relay", ...outcome });
  if (!outcome.ok) { // the fallback: the document is shown confined, in place of this page
    state.phase = "fallback";
    await call({ type: "host-failed", docs: c.docs, kept: c.kept, url: location.pathname + location.search, remember: c.remember, rememberMs: c.rememberMs, reason: outcome.reason, ms: outcome.ms });
    log({ ev: "fallback-reload" }); location.reload(); return;
  }
  // 3. the port, tied to this service by this page, then the one-time id
  const gave = waitFor("relay-gave"); await give(); await gave;
  const exp = waitFor("relay-expected"); relay.contentWindow.postMessage({ type: "expect", inner, path: docPath, kept: c.kept }, hostOrigin); await exp;
  state.phase = "report"; state.url = host + docPath + location.hash;
  report.src = state.url; report.addEventListener("load", () => { state.phase = "done"; state.ms = Math.round(performance.now() - t0); log({ ev: "report-loaded", ms: state.ms }); }, { once: true });
}
