// PROTOTYPE. SharedWorker at the app's origin: the stand-in for the shared session (ADR-0004-003).
// It holds the one "session" (here: fetches of /__device/...), the kept answers, the memory of a failed document host,
// and the ports that it hands out. A port for the app's worker may ask for any service; a port for the document host
// is TIED to one tunnel/service by whoever asked for it (the wrapper, from its own URL).
const conns = new Set();
const kept = new Map();          // one-time id -> { status, headers, body, tunnel, service, timer }
const held = new Map();          // a head that the worker has seen, whose body waits for its decision
const failed = new Map();        // docs template -> time until which the document host counts as failed
const confineOnce = new Map();   // url -> kept id: the next request for it is answered from the kept answer, confined
const TTL = 5000;                // how long a kept answer waits for its first navigation
const S = { requests: 0, kept: 0, keptFetched: 0, keptExpired: 0, refused: 0, workerPorts: 0, docPorts: 0 };
const ev = (o) => fetch("/__event", { method: "POST", body: JSON.stringify({ who: "shared", ...o }) }).catch(() => {});
const rand = () => crypto.randomUUID().replace(/-/g, "");
const isDoc = (h) => /^(text\/html|application\/xhtml\+xml|image\/svg\+xml)/i.test(h["content-type"] || "");
const enc = (s) => new TextEncoder().encode(s).buffer;

onconnect = (e) => {
  const c = { port: e.ports[0], person: null };
  conns.add(c); c.port.onmessage = (m) => onPage(c, m); c.port.start?.();
};

function onPage(c, m) {
  const d = m.data;
  if (d.type === "signin") c.person = d.person || null;
  else if (d.type === "bye") conns.delete(c);
  else if (d.type === "whoami") { // ADR-0004-005 decision 6: a request that leads to no tab uses the one person signed in over all tabs
    const people = [...new Set([...conns].map((x) => x.person).filter(Boolean))];
    c.port.postMessage({ type: "whoami", id: d.id, person: people.length === 1 ? people[0] : null, people: people.length });
  }
  else if (d.type === "serve-worker" && m.ports[0]) { S.workerPorts++; const p = m.ports[0]; p.onmessage = (r) => workerReq(p, r.data); }
  else if (d.type === "serve-doc" && m.ports[0]) { S.docPorts++; const tied = { tunnel: d.tunnel, service: d.service, mode: d.mode }; const p = m.ports[0]; p.onmessage = (r) => docReq(p, r.data, tied); c.port.postMessage({ type: "serve-doc", id: d.id }); }
  else if (d.type === "host-failed") {
    if (d.remember) failed.set(d.docs, Date.now() + (d.rememberMs || 60000));
    if (d.kept && kept.has(d.kept)) confineOnce.set(d.url, d.kept); // the wrapper reloads itself: that one request gets the kept answer, confined
    ev({ ev: "host-failed", reason: d.reason, ms: d.ms, remember: !!d.remember });
    c.port.postMessage({ type: "host-failed", id: d.id });
  }
  else if (d.type === "stats") c.port.postMessage({ type: "stats", id: d.id, ...S, keptNow: kept.size, heldNow: held.size, confineOnceNow: confineOnce.size, people: [...new Set([...conns].map((x) => x.person).filter(Boolean))], conns: conns.size, failedUntil: Object.fromEntries(failed) });
  else if (d.type === "ttl") { /* fixed in this prototype */ }
}

async function deviceFetch(tunnel, service, pathSearch, method, headers, body) {
  S.requests++;
  const resp = await fetch(`/__device/${tunnel}/${service}${pathSearch}`, { method, headers, body: method === "GET" || method === "HEAD" ? undefined : body, cache: "no-store" });
  return { status: +resp.headers.get("x-raw-status"), headers: JSON.parse(resp.headers.get("x-raw-headers")), body: resp.body };
}
const parse = (url) => { const m = url.match(/^\/_zaet\/([^/]+)\/([^/]+)(\/.*)?$/); return m && { tunnel: m[1], service: m[2], rest: m[3] || "/" }; };
const reply = (p, id, d, transfer = []) => p.postMessage({ id, ...d }, transfer);
function keep(d, tunnel, service) {
  const id = rand(); const k = { ...d, tunnel, service };
  k.timer = setTimeout(() => { if (kept.delete(id)) { S.keptExpired++; try { k.body?.cancel(); } catch {} ev({ ev: "kept-expired", id: id.slice(0, 6) }); } }, TTL);
  kept.set(id, k); S.kept++; ev({ ev: "kept", id: id.slice(0, 6), service: `${tunnel}/${service}`, type: d.headers["content-type"] }); return id;
}

// ---- the app's worker: any service of the tunnels, whole request in, answer out
async function workerReq(p, r) {
  if (r.op === "stream" || r.op === "keep" || r.op === "drop") {
    const h = held.get(r.ref); held.delete(r.ref); if (!h) return reply(p, r.id, { error: "nothing held" });
    if (r.op === "stream") return reply(p, r.id, { stream: h.body }, h.body ? [h.body] : []);
    if (r.op === "drop") { try { h.body?.cancel(); } catch {} return reply(p, r.id, { dropped: true }); }
    return reply(p, r.id, { kept: keep(h, h.tunnel, h.service) });
  }
  const t = parse(r.url); if (!t) return reply(p, r.id, { status: 400, headers: {}, body: enc("bad url") });
  // the document host failed a moment ago and the wrapper reloaded: answer from what it kept, confined
  if (confineOnce.has(r.url)) { const id = confineOnce.get(r.url); confineOnce.delete(r.url); const k = kept.get(id); if (k) { kept.delete(id); clearTimeout(k.timer); ev({ ev: "confined-from-kept", id: id.slice(0, 6) }); return reply(p, r.id, { status: k.status, headers: k.headers, stream: k.body, confinedFromKept: true }, k.body ? [k.body] : []); } }
  const down = r.docs && (failed.get(r.docs) || 0) > Date.now();
  const d = await deviceFetch(t.tunnel, t.service, t.rest, r.method, r.headers, r.body);
  if (down && (r.hold || r.keepHtml)) { ev({ ev: "host-remembered-down", url: r.url }); return reply(p, r.id, { status: d.status, headers: d.headers, stream: d.body, hostDown: true }, d.body ? [d.body] : []); }
  if (r.keepHtml) {  // the one-step variant: the SharedWorker decides by content-type
    if (isDoc(d.headers) && d.status < 300) return reply(p, r.id, { status: d.status, headers: d.headers, kept: keep({ ...d }, t.tunnel, t.service) });
    return reply(p, r.id, { status: d.status, headers: d.headers, stream: d.body }, d.body ? [d.body] : []);
  }
  if (r.hold) { held.set(r.id, { ...d, tunnel: t.tunnel, service: t.service }); return reply(p, r.id, { status: d.status, headers: d.headers, held: r.id }); }
  reply(p, r.id, { status: d.status, headers: d.headers, stream: d.body }, d.body ? [d.body] : []);
}

// ---- a port for the document host: tied to the one service that its wrapper named
async function docReq(p, r, tied) {
  if (!r || typeof r.url !== "string" || !r.url.startsWith("/")) return;
  let rest;
  if (tied.mode === "x") { // the path is the app's: /_zaet/<tunnel>/<service>/...
    const t = parse(r.url);
    if (!t || t.tunnel !== tied.tunnel || t.service !== tied.service) { S.refused++; ev({ ev: "refused", asked: r.url.slice(0, 60), tiedTo: `${tied.tunnel}/${tied.service}` }); return reply(p, r.id, { status: 403, headers: { "content-type": "text/plain" }, body: enc(`this port is for ${tied.tunnel}/${tied.service}`) }); }
    rest = t.rest;
  } else rest = r.url; // the path is the service's own: there is no other service to name
  if (r.kept) {
    const k = kept.get(r.kept);
    if (k && k.tunnel === tied.tunnel && k.service === tied.service) { kept.delete(r.kept); clearTimeout(k.timer); S.keptFetched++; ev({ ev: "kept-fetched", id: r.kept.slice(0, 6) }); return reply(p, r.id, { status: k.status, headers: k.headers, stream: k.body, fromKept: true }, k.body ? [k.body] : []); }
    ev({ ev: "kept-miss", id: String(r.kept).slice(0, 6) });
  }
  const d = await deviceFetch(tied.tunnel, tied.service, rest, r.method, r.headers, r.body);
  reply(p, r.id, { status: d.status, headers: d.headers, stream: d.body }, d.body ? [d.body] : []);
}
