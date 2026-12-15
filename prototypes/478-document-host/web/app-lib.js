// PROTOTYPE. The app's page: registers the worker, connects the SharedWorker, signs the person in, gives the worker a port.
const Q = new URLSearchParams(location.search); const CFG = window.ZAET_CFG ?? Q.get("cfg") ?? "{}", PERSON = window.ZAET_PERSON ?? Q.get("person");
const shared = new SharedWorker("/shared.js"); shared.port.start();
window.received = []; window.frames_ = [];
let n = 0; const calls = new Map();
shared.port.addEventListener("message", (e) => { const w = calls.get(e.data.id); if (w) { calls.delete(e.data.id); w(e.data); } });
window.call = (msg) => new Promise((r) => { const id = ++n; calls.set(id, r); shared.port.postMessage({ ...msg, id }); });
let me = PERSON || null;
if (me) shared.port.postMessage({ type: "signin", person: me });
window.signin = (p) => { me = p; shared.port.postMessage({ type: "signin", person: p }); };
function hand() { const mc = new MessageChannel(); shared.port.postMessage({ type: "serve-worker" }, [mc.port1]); navigator.serviceWorker.controller.postMessage({ type: "port" }, [mc.port2]); }
navigator.serviceWorker.addEventListener("message", (e) => { if (e.data?.type === "who") e.ports[0].postMessage({ person: me }); if (e.data?.type === "need-port") { window.needPort = (window.needPort || 0) + 1; hand(); } });
addEventListener("pagehide", () => shared.port.postMessage({ type: "bye" }));
// every message that reaches the app's page, with who sent it
addEventListener("message", (e) => { if (e.data?.type === "who" && e.origin === location.origin && e.source !== window) { e.source.postMessage({ type: "who-is", person: me }, e.origin); return; } const fs = [...document.querySelectorAll("iframe")]; received.push({ origin: e.origin, data: e.data, source: e.source === window ? "self" : fs.some((f) => f.contentWindow === e.source) ? "an iframe of the page" : fs.some((f) => { try { return f.contentWindow.frames[0] === e.source; } catch { return false; } }) ? "frames[0] of an iframe (the report)" : "other" }); });
window.ready = (async () => {
  await navigator.serviceWorker.register("/sw-app.js?cfg=" + encodeURIComponent(CFG), { scope: "/", updateViaCache: "none" });
  await navigator.serviceWorker.ready; if (!navigator.serviceWorker.controller) await new Promise((r) => navigator.serviceWorker.addEventListener("controllerchange", r, { once: true }));
  hand(); return true;
})();
window.show = (url, id = "f1", style = "width:640px;height:420px;border:1px solid #888") => { const f = document.createElement("iframe"); f.id = id; f.setAttribute("style", style); f.src = url; document.body.append(f); return f; };
window.stats = () => call({ type: "stats" });
