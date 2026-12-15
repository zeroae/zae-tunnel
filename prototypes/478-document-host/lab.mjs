// PROTOTYPE, throwaway. One process, two HTTP servers on loopback:
//   the APP  (a.localhost:PA)  serves the page, the worker, the SharedWorker and "the device" (/__device/...), and counts what the device sees;
//   the DOCUMENT HOST (<name>.b.localhost:PD) serves two files of ours (/_zaet-host/relay.html and /_zaet-host/sw.js) and nothing else.
// No tunnel, no AWS. The "device" is a table of files behind /__device/<tunnel>/<service>/<path>, which answers with an
// envelope (always 200, the real status and headers in x-raw-*), so that a redirect or a 404 reaches the SharedWorker as data.
import http from "node:http";
import fs from "node:fs";
import zlib from "node:zlib";
import crypto from "node:crypto";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";

const HERE = path.dirname(fileURLToPath(import.meta.url));
export const wait = (ms) => new Promise((r) => setTimeout(r, ms));

// ------------------------------------------------------------------ names at the document host
const B32 = "abcdefghijklmnopqrstuvwxyz234567";
export function base32(buf) { let bits = 0, v = 0, out = ""; for (const b of buf) { v = (v << 8) | b; bits += 8; while (bits >= 5) { out += B32[(v >>> (bits - 5)) & 31]; bits -= 5; } } if (bits) out += B32[(v << (5 - bits)) & 31]; return out; }
const h32 = (...p) => base32(crypto.createHash("sha256").update(p.join("\n")).digest());
export const docName = (broker, person, tunnel, service, app) => (app ? h32(app, h32(broker, person, tunnel, service)) : h32(broker, person, tunnel, service));

// ------------------------------------------------------------------ browser
const PW_DISABLED = "--disable-features=" + ["AvoidUnnecessaryBeforeUnloadCheckSync","DestroyProfileOnBrowserClose","HttpsUpgrades","HttpsFirstBalancedModeAutoEnable","LensOverlay","MediaRouter","PaintHolding","ThirdPartyStoragePartitioning","AvoidCorsURLLoaderRestartOnRedirect","TcpPortRandomizationWin","OptimizationHints","NetworkTimeServiceQuerying","AimEnabled","PreconnectToSearch","msForceBrowserSignIn","msEdgeUpdateLaunchServicesPreferredVersion"].join(",");
const KEEP_OFF = ["AvoidUnnecessaryBeforeUnloadCheckSync","DestroyProfileOnBrowserClose","HttpsUpgrades","HttpsFirstBalancedModeAutoEnable","LensOverlay","MediaRouter","PaintHolding","AvoidCorsURLLoaderRestartOnRedirect","TcpPortRandomizationWin","OptimizationHints","NetworkTimeServiceQuerying","AimEnabled","PreconnectToSearch","msForceBrowserSignIn","msEdgeUpdateLaunchServicesPreferredVersion"];
// Playwright turns ThirdPartyStoragePartitioning off; here it stays on, as in a user's Chromium.
const launchOpts = (extra, off = []) => ({ channel: "chromium", headless: true, ignoreDefaultArgs: [PW_DISABLED], args: ["--disable-features=" + [...KEEP_OFF, ...off].join(","), ...extra] });
export const launch = (extra = []) => chromium.launch(launchOpts(extra));
// A profile whose Preferences block third-party cookies and storage (the setting of Settings > Privacy > Block third-party cookies).
export async function launchBlocking(dir, { partitioning = true, extra = [] } = {}) {
  fs.mkdirSync(path.join(dir, "Default"), { recursive: true });
  fs.writeFileSync(path.join(dir, "Default", "Preferences"), JSON.stringify({ profile: { cookie_controls_mode: 1, block_third_party_cookies: true } }));
  return chromium.launchPersistentContext(dir, launchOpts(extra, partitioning ? [] : ["ThirdPartyStoragePartitioning"]));
}

// ------------------------------------------------------------------ what the device serves
function png(w, h, [r, g, b]) {
  const crcT = (buf) => { const c = Buffer.alloc(4); c.writeUInt32BE(zlib.crc32(buf) >>> 0); return c; };
  const chunk = (t, d) => { const len = Buffer.alloc(4); len.writeUInt32BE(d.length); const td = Buffer.concat([Buffer.from(t), d]); return Buffer.concat([len, td, crcT(td)]); };
  const ihdr = Buffer.alloc(13); ihdr.writeUInt32BE(w, 0); ihdr.writeUInt32BE(h, 4); ihdr[8] = 8; ihdr[9] = 2;
  const raw = Buffer.alloc((w * 3 + 1) * h); for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) { const o = y * (w * 3 + 1) + 1 + x * 3; raw[o] = r; raw[o + 1] = g; raw[o + 2] = b; }
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk("IHDR", ihdr), chunk("IDAT", zlib.deflateSync(raw)), chunk("IEND", Buffer.alloc(0))]);
}
const PNG = png(24, 24, [40, 130, 90]);
const PDF = Buffer.from("%PDF-1.1\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]>>endobj\ntrailer<</Root 1 0 R>>\n%%EOF\n");
const MARK = `<script>addEventListener("load",()=>requestAnimationFrame(()=>requestAnimationFrame(()=>{window.__painted=Date.now()})))</script>`;
const H = (t, ct = "text/html; charset=utf-8") => ({ status: 200, headers: { "content-type": ct }, body: t });
const page = (svc, title, body, extra = "") => H(`<!doctype html><meta charset=utf-8><title>${title}</title><link rel=stylesheet href="STYLE">${MARK}<body data-service="${svc}">${body}${extra}`);

// path is relative to the service's root. `rel` is how a file names the folder above it.
export function deviceFile(service, p, method, bodyIn, q) {
  const S = service.split("/")[1];
  const secret = `SECRET-OF-${service}`;
  if (p === "/secret.txt") return H(secret, "text/plain");
  if (p === "/other-secret.txt") return H(secret, "text/plain");
  if (p === "/style.css") return H(`h1{color:rgb(1,2,3);font:600 20px system-ui}body{font:14px system-ui;margin:12px}#p{color:rgb(9,99,9)}.box{border:1px solid #888;padding:4px;margin:4px 0}`, "text/css");
  if (p === "/app.js" || p === "/assets/app.js") return H(`window.APP_RAN=true;window.ASSET_PATH=${JSON.stringify(p)};document.getElementById("js")&&(document.getElementById("js").textContent="app.js ran")`, "text/javascript");
  if (p === "/pic.png") return { status: 200, headers: { "content-type": "image/png" }, body: PNG };
  if (p === "/evil-sw.js") return H(`// a service worker that the device would like the browser to keep\nself.addEventListener("fetch",()=>{})`, "text/javascript");
  if (p === "/noref.html") return H(`<!doctype html><meta charset=utf-8><meta name=referrer content=no-referrer><title>no referrer</title><body data-service="${service}"><h1>a document that sends no referrer</h1><a id=sub href="sub/page.html">a page in a subfolder</a>${MARK}`);
  if (p === "/data.txt") return H(`plain text of ${service}`, "text/plain; charset=utf-8");
  if (p === "/file.pdf") return { status: 200, headers: { "content-type": "application/pdf" }, body: PDF };
  if (p === "/redir") return { status: 302, headers: { location: "/sub/page.html", "content-type": "text/plain" }, body: "" };
  if (p === "/redir-rel") return { status: 302, headers: { location: "sub/page.html", "content-type": "text/plain" }, body: "" };
  if (p === "/doc.svg") return H(`<svg xmlns="http://www.w3.org/2000/svg" width="200" height="60"><script>window.SVG_RAN=true</script><rect width="200" height="60" fill="#cde"/><text x="8" y="34" font-family="sans-serif">SVG document of ${service}</text></svg>`, "image/svg+xml");
  if (p === "/search") return fix(page(S, "search", `<h1>search</h1><p id=q>q=${q.get("q")}</p><a id=back href="index.html">back</a>`));
  if (p === "/submit") return fix(page(S, "submit", `<h1>submitted</h1><p id=q>${method} body=${bodyIn.toString()}</p><a id=back href="index.html">back</a>`));
  if (p === "/sub/page.html") return fix(page(S, "sub page", `<h1>a sub page</h1><p id=p>the page in the subfolder</p><a id=back href="../index.html">back to the index</a><span id=js></span>`), "../style.css", `<script src="../app.js"></script>`);
  if (p === "/deep/a/b/c/report.html") return fix(page(S, "deep report", `<h1>deep report</h1><p id=p>four folders down</p><a id=back href="../../../../index.html">back</a><span id=js></span>`), "../../../../style.css", `<script src="../../../../app.js"></script>`);
  if (p === "/root.html") return fix(page(S, "root-relative", `<h1>root-relative URLs</h1><p id=p>x</p><img id=img src="/pic.png"><a id=toindex href="/index.html">index</a> <a id=redir href="/redir">root-relative redirect</a> <a id=redirrel href="/redir-rel">relative redirect</a><form id=fget action="/search" method=get><input name=q value=root><button id=bget>GET /search</button></form><span id=js></span>`), "/style.css", `<script src="/assets/app.js"></script>`);
  if (p === "/slow.html") return { status: 200, headers: { "content-type": "text/html; charset=utf-8" }, stream: { chunks: 200, ms: 20, head: `<!doctype html><title>slow</title><body><h1>slow report</h1>`, part: (i) => `<p>row ${i}</p><!--${"x".repeat(65536)}-->` } };
  if (p === "/stream.bin") return { status: 200, headers: { "content-type": "application/octet-stream" }, stream: { chunks: +q.get("n") || 10, ms: 50, part: () => "x".repeat(1024) } };
  if (p === "/probes.html") return fix(page(S, "probes", PROBES, ""), "style.css", `<script>${PROBE_JS}</script>`);
  if (p === "/" || p === "/index.html") {
    return fix(page(S, "coverage report", `<h1 id=h>Coverage report</h1><p id=p>lines 91%, branches 78%</p><p class=box>script: <span id=js>(app.js has not run)</span></p>
<img id=img src="pic.png" width=48 height=48 alt="chart">
<ul><li><a id=sub href="sub/page.html">a page in a subfolder</a>
<li><a id=deep href="deep/a/b/c/report.html">four folders down</a>
<li><a id=svg href="doc.svg">an SVG document</a>
<li><a id=root href="root.html">root-relative URLs</a>
<li><a id=probes href="probes.html">probes</a></ul>
<form id=fget action="search" method=get><input name=q value=cov><button id=bget>GET form</button></form>
<form id=fpost action="submit" method=post><input name=q value=cov><button id=bpost>POST form</button></form>`), "style.css", `<script src="app.js"></script>`);
  }
  return { status: 404, headers: { "content-type": "text/plain" }, body: "device: no such file " + p };
}
// page() writes STYLE as a placeholder; fix() puts in the right relative URL and appends the script.
function fix(r, style = "style.css", tail = `<script src="app.js"></script>`) { r.body = r.body.replace("STYLE", style) + tail; return r; }
const PROBES = `<h1>probes</h1><pre id=out></pre>
<button id=b-open onclick="window.__click.open=String(window.open('/x.html'))">window.open</button>
<a id=l-blank target=_blank href="data.txt">target=_blank</a>
<a id=l-dl download="x.txt" href="data.txt">download link</a>
<button id=b-top onclick="try{top.location='http://c.localhost:'+location.port.replace(/^/,'')+'/__top-hit'}catch(e){window.__click.top=e.name}">top.location</button>
<button id=b-parent onclick="try{parent.location='http://c.localhost/__parent-hit'}catch(e){window.__click.parent=e.name}">parent.location</button>`;
const PROBE_JS = `window.__click={};window.__auto={};
try{window.__auto.open=String(window.open('/x.html'))}catch(e){window.__auto.open=e.name}
try{top.location='http://c.localhost/__top-hit-auto';window.__auto.top="assigned"}catch(e){window.__auto.top=e.name}
try{parent.location='http://c.localhost/__parent-hit-auto';window.__auto.parent="assigned"}catch(e){window.__auto.parent=e.name}`;

// ------------------------------------------------------------------ the lab
const WEB = path.join(HERE, "web");
const MIME = { ".html": "text/html; charset=utf-8", ".js": "text/javascript", ".css": "text/css" };

export async function startLab(o = {}) {
  const S = { docCfg: { mode: "y", guard: false, app: "", check: false, ancestors: "" }, device: [], events: [], appHits: [], docHits: [], cookies: [], docMode: "up", swVersion: "v1", deviceDelay: o.deviceDelay ?? 0, t0: Date.now() };
  let devN = 0;
  const ev = (e) => S.events.push({ t: Date.now() - S.t0, ...e });
  const send = (r, code, type, body, h = {}) => { r.writeHead(code, { "content-type": type, "cache-control": "no-store", ...h }); r.end(body); };
  const read = (q) => new Promise((res) => { const c = []; q.on("data", (d) => c.push(d)); q.on("end", () => res(Buffer.concat(c))); });

  // ---- the app
  const app = http.createServer(async (q, r) => {
    const body = await read(q); const host = (q.headers.host || "").split(":")[0]; const u = new URL(q.url, "http://x");
    if (u.pathname === "/__event") { try { ev(JSON.parse(body.toString())); } catch {} return send(r, 200, "text/plain", ""); }
    if (u.pathname === "/__state") return send(r, 200, "application/json", JSON.stringify({ device: S.device, events: S.events, docMode: S.docMode, appHits: S.appHits, docHits: S.docHits, cookies: S.cookies, now: Date.now() - S.t0 }), { "access-control-allow-origin": "*" });
    if (u.pathname === "/__reset") { S.device.length = 0; S.events.length = 0; S.appHits.length = 0; S.docHits.length = 0; S.cookies.length = 0; return send(r, 200, "text/plain", "ok"); }
    if (u.pathname === "/__control") { const m = u.searchParams.get("docHost"); if (m) await lab.setDocMode(m); if (u.searchParams.get("sw")) S.swVersion = u.searchParams.get("sw"); if (u.searchParams.get("delay")) S.deviceDelay = +u.searchParams.get("delay"); return send(r, 200, "application/json", JSON.stringify({ docMode: S.docMode })); }
    if (u.pathname === "/cookies") { S.cookies.push({ host, path: q.url, method: q.method, cookie: q.headers.cookie ?? null, site: q.headers["sec-fetch-site"] ?? null, origin: q.headers.origin ?? null }); return send(r, 200, "text/plain", "ok", { "access-control-allow-origin": q.headers.origin || "*", "access-control-allow-credentials": "true" }); }
    if (u.pathname.startsWith("/__device/")) {
      const [, , tunnel, service, ...rest] = u.pathname.split("/"); const p = "/" + rest.join("/");
      const e = { n: ++devN, t: Date.now() - S.t0, method: q.method, service: `${tunnel}/${service}`, path: p + u.search, bytesIn: body.length, done: null };
      S.device.push(e);
      if (S.deviceDelay) await wait(S.deviceDelay);
      const f = deviceFile(`${tunnel}/${service}`, p, q.method, body, u.searchParams);
      const hdr = { "x-raw-status": String(f.status), "x-raw-headers": JSON.stringify(f.headers), "content-type": f.headers["content-type"] || "application/octet-stream" };
      if (f.stream) {
        r.writeHead(200, { ...hdr, "cache-control": "no-store" }); let i = 0; let closed = false;
        r.on("close", () => { closed = true; e.done = i >= f.stream.chunks ? "complete" : `aborted after ${i} of ${f.stream.chunks} chunks`; });
        if (f.stream.head) r.write(f.stream.head);
        const tick = () => { if (closed) return; if (i >= f.stream.chunks) return r.end(); const ok = r.write(f.stream.part(i++)); if (ok) setTimeout(tick, f.stream.ms); else r.once("drain", () => setTimeout(tick, f.stream.ms)); };
        return tick();
      }
      e.done = "complete"; return send(r, 200, hdr["content-type"], f.body, hdr);
    }
    S.appHits.push(`${q.method} ${q.url}`);
    if (u.pathname.startsWith("/_zaet/")) return send(r, 404, "text/plain", "app 404 (a miss: the worker should have answered)");
    const name = u.pathname === "/" ? "index.html" : u.pathname.slice(1);
    if (/^[\w.-]+$/.test(name) && fs.existsSync(path.join(WEB, name))) {
      const extra = u.pathname === "/" || name === "demo.html" || name === "index.html" ? { "set-cookie": ["sid_strict=S; Path=/; HttpOnly; SameSite=Strict", "sid_lax=L; Path=/; HttpOnly; SameSite=Lax", "sid_domain=Dm; Path=/; Domain=a.localhost; SameSite=Lax"] } : {};
      return send(r, 200, MIME[path.extname(name)] || "text/plain", fs.readFileSync(path.join(WEB, name)), { ...extra, ...(name === "sw-app.js" ? { "service-worker-allowed": "/" } : {}) });
    }
    send(r, 404, "text/plain", "app 404");
  });

  // ---- the document host
  const sockets = new Set();
  const doc = http.createServer(async (q, r) => {
    const host = (q.headers.host || "").split(":")[0]; const u = new URL(q.url, "http://x"); const body = await read(q);
    S.docHits.push({ t: Date.now() - S.t0, host, path: u.pathname + u.search, method: q.method });
    if (S.docMode === "hang") return; // accepts, never answers
    if (S.docMode === "404") return send(r, 404, "text/plain", "document host: 404");
    if (u.pathname === "/_zaet-host/event") { try { ev(JSON.parse(body.toString())); } catch {} return send(r, 200, "text/plain", ""); }
    // The two files are static. What the app's author would write into them (its origin, the way of the paths) is put in here.
    const bake = (t) => t.replaceAll("__MODE__", S.docCfg.mode).replaceAll("__GUARD__", S.docCfg.guard ? "1" : "0").replaceAll("__APP__", S.docCfg.app).replaceAll("__VERSION__", S.swVersion).replaceAll("__CHECK__", S.docCfg.check ? "1" : "0");
    if (u.pathname === "/_zaet-host/relay.html") return send(r, 200, "text/html", bake(fs.readFileSync(path.join(WEB, "relay.html"), "utf8")), S.docCfg.ancestors ? { "content-security-policy": "frame-ancestors " + S.docCfg.ancestors } : {});
    if (u.pathname === "/_zaet-host/sw.js") return send(r, 200, "text/javascript", bake(fs.readFileSync(path.join(WEB, "sw-doc.js"), "utf8")), { "service-worker-allowed": "/" });
    if (u.pathname === "/_zaet-host/probe.html") return send(r, 200, "text/html", fs.readFileSync(path.join(WEB, "probe.html")));
    if (u.pathname === "/_zaet-host/cookies") { S.cookies.push({ host, path: q.url, cookie: q.headers.cookie ?? null }); return send(r, 200, "text/plain", "ok"); }
    send(r, 404, "text/plain", "document host: 404 (no worker answered " + u.pathname + ")");
  });
  doc.on("connection", (s) => { sockets.add(s); s.on("close", () => sockets.delete(s)); });
  const listen = (srv, port) => new Promise((res, rej) => { srv.once("error", rej); srv.listen(port, "127.0.0.1", () => res(srv.address().port)); });
  const PA = await listen(app, o.appPort ?? 0); const PD = await listen(doc, o.docPort ?? 0);
  S.docCfg.app = `http://a.localhost:${PA}`;
  const lab = {
    PA, PD, S, A: `http://a.localhost:${PA}`, ev,
    docs: (variant = "site", extra = "") => (variant === "sub" ? `http://*.a.localhost:${PD}` : variant === "dead-name" ? `http://*.nxdomain.invalid:${PD}` : `http://*.b.localhost:${PD}`) + extra,
    async setDocMode(m) { // up | hang | 404 | refuse
      S.docMode = m; if (m === "refuse") { for (const s of sockets) s.destroy(); await new Promise((res) => doc.close(res)); } else if (!doc.listening) await listen(doc, PD);
      if (m !== "refuse" && S.docMode !== m) S.docMode = m; return m;
    },
    reset() { S.device.length = 0; S.events.length = 0; S.appHits.length = 0; S.docHits.length = 0; S.cookies.length = 0; },
    deviceCount: (p, svc) => S.device.filter((d) => (!svc || d.service === svc) && d.path === p).length,
    async close() { for (const s of sockets) s.destroy(); app.closeAllConnections(); app.close(); doc.closeAllConnections?.(); doc.close(); },
  };
  return lab;
}

// the config that the app page hands its worker, as a URL-safe string
export const cfgFor = (lab, extra = {}) => encodeURIComponent(JSON.stringify({ broker: "broker.test", docs: lab.docs("site"), trusted: ["desk/trusted"], noDocs: ["desk/confined"], decide: "worker", ...extra }));
export const appUrl = (lab, { person = "alice", cfg = {} } = {}) => `${lab.A}/?person=${person}&cfg=${cfgFor(lab, cfg)}`;

// ------------------------------------------------------------------ helpers for the scripts
export async function openApp(lab, ctx, { person = "alice", cfg = {} } = {}) {
  lab.S.docCfg.mode = cfg.pathMode || "y"; lab.S.docCfg.guard = !!cfg.guard; lab.S.docCfg.check = !!cfg.check; lab.S.docCfg.ancestors = cfg.ancestors ? lab.A : "";
  const page = await ctx.newPage(); page.on("pageerror", (e) => (page.errors ??= []).push(e.message));
  await page.goto(appUrl(lab, { person, cfg })); await page.evaluate(() => window.ready); return page;
}
// the frame of the report: the one at the document host that is not the relay
export const reportFrame = (page, name) => page.frames().find((f) => { let u; try { u = new URL(f.url()); } catch { return false; } return /^[a-z2-7]{52}\.(a|b)\.localhost$/.test(u.hostname) && !u.pathname.startsWith("/_zaet-host/") && (!name || u.hostname.startsWith(name)); });
export async function until(fn, ms = 8000, step = 50) { const t = Date.now(); for (;;) { const v = await fn(); if (v) return v; if (Date.now() - t > ms) return null; await wait(step); } }
export const reportUp = (page) => until(() => reportFrame(page) && reportFrame(page).evaluate(() => document.readyState === "complete" && !!window.__painted).catch(() => false));

// A walk through the coverage-like report in one frame, with real clicks. Returns what it saw at each step.
export async function tour(getFrame, { root = "" } = {}) {
  const out = {}; const fr = () => getFrame();
  const settle = async (frag) => { await until(async () => { const f = fr(); if (!f) return false; try { return f.url().includes(frag) && (await f.evaluate(() => document.readyState === "complete")); } catch { return false; } }); await wait(80); };
  const snap = async () => fr().evaluate(() => ({ path: location.pathname + location.search, title: document.title, h1: document.querySelector("h1")?.textContent, color: document.querySelector("h1") && getComputedStyle(document.querySelector("h1")).color, js: !!window.APP_RAN, img: document.getElementById("img")?.naturalWidth ?? null, origin: location.origin, q: document.getElementById("q")?.textContent ?? null }));
  const click = async (sel, frag) => { await fr().click(sel, { timeout: 4000 }); await settle(frag); };
  await settle("index.html"); out.index = await snap();
  await click("#sub", "/sub/page.html"); out.sub = await snap(); await click("#back", "index.html"); out.backFromSub = (await snap()).path;
  await click("#bget", "/search"); out.get = await snap(); await click("#back", "index.html");
  await click("#bpost", "/submit"); out.post = await snap(); await click("#back", "index.html");
  await click("#deep", "/deep/a/b/c/report.html"); out.deep = await snap(); await click("#back", "index.html");
  await click("#svg", "/doc.svg"); out.svg = await fr().evaluate(() => ({ ran: window.SVG_RAN === true, type: document.contentType, origin: location.origin })); await fr().evaluate(() => history.back()); await settle("index.html");
  return out;
}
// did every step of a tour work? (the styles loaded, the scripts ran, the image loaded, the forms and the links went through)
export function tourOk(t) {
  const styled = (x) => x.color === "rgb(1, 2, 3)", ran = (x) => x.js;
  return styled(t.index) && ran(t.index) && t.index.img > 0 && styled(t.sub) && ran(t.sub) && t.backFromSub.endsWith("index.html") && t.get.q === "q=cov" && /\/search\?q=cov$/.test(t.get.path) && /POST body=q=cov/.test(t.post.q) && styled(t.deep) && ran(t.deep) && t.svg.ran && /svg/.test(t.svg.type);
}
