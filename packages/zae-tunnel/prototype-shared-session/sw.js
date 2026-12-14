// PROTOTYPE. The service worker: it answers what a page asks under /tunnel/ through a port
// to the SharedWorker, which a page hands it. It holds nothing that outlives a stop.
const VERSION = "__VERSION__";
const SKIP_WAITING = __SKIP__;
const LOCKS = __LOCKS__;
const me = Math.random().toString(36).slice(2, 8);
const startedAt = Date.now();

const report = new WebSocket(`${location.origin.replace("http", "ws")}/report?from=sw&id=${me}&version=${VERSION}`);
const queued = [];
const tell = (event, more = {}) => {
  const text = JSON.stringify({ event, sw: me, version: VERSION, ...more });
  if (report.readyState === 1) report.send(text);
  else queued.push(text);
};
report.onopen = () => queued.splice(0).forEach((t) => report.send(t));
tell("sw-start");

let port; // to the SharedWorker
let waiting = []; // requests that wait for one
const answers = new Map();
let nextId = 0;

const myLock = `sw-${me}-${startedAt}`;
if (LOCKS) navigator.locks.request(myLock, () => new Promise(() => {}));
let retries = []; // of the requests sent to a SharedWorker that then died
const bodies = new Set(); // under way: a body from a dead worker neither ends nor errors

function use(to) {
  port = to;
  waiting.splice(0).forEach((resolve) => resolve(to));
}

/** What comes on the port: the SharedWorker's name, or an answer. */
function fromShared(to, data) {
  if (data.type === "ping") return to.postMessage({ type: "pong" });
  if (data.type === "hello") {
    if (!LOCKS) return;
    use(to);
    to.postMessage({ type: "hello", lock: myLock });
    return void navigator.locks.request(`shared-${data.shared}`, () => {
      tell("sw-shared-died", { current: port === to, unanswered: retries.filter((r) => r.to === to).length });
      if (port === to) port = undefined;
      retries.filter((r) => r.to === to).forEach((r) => r.retry());
      bodies.forEach((b) => b.to === to && b.fail());
    });
  }
  answers.get(data.id)?.(data);
  answers.delete(data.id);
}

self.addEventListener("install", () => SKIP_WAITING && self.skipWaiting());
self.addEventListener("activate", (event) => event.waitUntil(self.clients.claim()));
self.addEventListener("message", (event) => {
  if (event.data.type === "port") {
    const to = event.ports[0];
    to.onmessage = ({ data }) => fromShared(to, data);
    // With the lock, a port is used only once its SharedWorker has named its own: one
    // that died before that would never be found out.
    if (!LOCKS) use(to);
  } else if (event.data.type === "claim") {
    event.waitUntil(self.clients.claim());
  }
});

/** The port there is, or one that a page is asked for. */
async function toShared() {
  if (port) return { port, asked: false };
  const got = new Promise((resolve) => waiting.push(resolve));
  const pages = await self.clients.matchAll({ type: "window" });
  tell("sw-asks-for-port", { pages: pages.length });
  for (const page of pages) page.postMessage({ type: "need-port" });
  return { port: await got, asked: true };
}

self.addEventListener("fetch", (event) => {
  const url = new URL(event.request.url);
  const match = /^\/tunnel\/([^/]+)\/([^/]+)(\/.*)$/.exec(url.pathname);
  if (url.origin !== location.origin || !match) return;
  event.respondWith(answer(event, match, url.search));
});

async function answer(event, [, tunnel, service, path], search) {
  const began = performance.now();
  const id = ++nextId;
  const full = path + search;
  event.request.signal.addEventListener("abort", () => tell("sw-signal-abort", { path: full }));
  const headers = [...event.request.headers].filter(([name]) => name === "range" || name === "accept");
  let got;
  let from; // the port that answered
  while (!got) {
    const { port: to, asked } = await toShared();
    if (asked) tell("sw-got-port", { path: full, ms: performance.now() - began });
    got = await new Promise((resolve) => {
      answers.set(id, resolve);
      // Only the liveness lock ever retries; without it a lost message waits for ever.
      retries.push({ to, id, retry: () => resolve(undefined) });
      to.postMessage({ type: "fetch", id, tunnel, service, path: full, headers });
    });
    retries = retries.filter((r) => r.id !== id);
    from = to;
  }
  if (got.error) return new Response(got.error, { status: 502 });
  let body = null;
  if (got.body) {
    const reader = got.body.getReader();
    const its = { to: from };
    body = new ReadableStream({
      start(c) {
        its.fail = () => {
          bodies.delete(its);
          tell("sw-body-failed", { path: full });
          c.error(new TypeError("the SharedWorker is gone"));
        };
        if (LOCKS) bodies.add(its);
      },
      async pull(c) {
        try {
          const { value, done } = await reader.read();
          if (!bodies.has(its) && LOCKS) return;
          if (done) return bodies.delete(its), c.close();
          c.enqueue(value);
        } catch (error) {
          tell("sw-body-error", { path: full, error: String(error) });
          c.error(error);
        }
      },
      cancel() {
        bodies.delete(its);
        tell("sw-cancel", { path: full });
        return reader.cancel();
      },
    });
  }
  tell("sw-answered", { path: full, status: got.status });
  return new Response(body, { status: got.status, headers: got.headers });
}
