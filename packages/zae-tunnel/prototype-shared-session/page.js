// PROTOTYPE. What every tab runs: it connects to the SharedWorker, registers the service
// worker, hands it a port, and offers `window.p` to whoever drives it.
const config = window.CONFIG;
const log = [];
const reports = new WebSocket(`${location.origin.replace("http", "ws")}/report?from=page&id=${config.tab}`);
const open = new Promise((r) => (reports.onopen = r));
reports.onmessage = ({ data }) => {
  const message = JSON.parse(data);
  if (message.cmd) window.p.onCommand?.(message);
  else window.p.onServer?.(message);
};
const tell = async (event, more = {}) => {
  log.push({ at: Date.now(), event, ...more });
  await open;
  reports.send(JSON.stringify({ event, ...more }));
};

// One lock for as long as the tab lives, by which the SharedWorker counts tabs.
const tabLock = new Promise((granted) =>
  navigator.locks.request(`tab-${config.tab}`, () => (granted(), new Promise(() => {}))));

// Who holds the session: a SharedWorker, or the leader among the tabs (`HOLDER=leader`).
const leading = config.holder === "leader";
const asks = new Map();
let nextAsk = 0;
let handPort;
let ask;
let shared;
let holder; // the leader variant: set in the tab that leads
let workerUrl_;

self.NO_LOCK_WAIT = config.noLockWait;
if (!leading) {
  const workerUrl = workerUrl_ = `/shared.js?${new URLSearchParams({ broker: config.broker, token: config.token, ...(config.noLockWait ? { nolockwait: 1 } : {}), ...(config.end ? { end: config.end.how, watch: config.end.watch ?? "message", grace: config.end.grace ?? 0, ...(config.end.returning ? { returning: 1 } : {}) } : {}) })}`;
  shared = new SharedWorker(workerUrl, { type: "module", extendedLifetime: config.extended });
  shared.onerror = (e) => tell("shared-error", { message: e.message });
  shared.port.onmessage = ({ data }) => {
    asks.get(data.ask)?.(data.state);
    asks.delete(data.ask);
  };
  ask = (type) =>
    new Promise((resolve) => {
      const id = ++nextAsk;
      asks.set(id, resolve);
      shared.port.postMessage({ type, ask: id });
    });
  tabLock.then(() => shared.port.postMessage({ type: "tab-lock", name: `tab-${config.tab}` }));
  if (config.end?.returning) navigation.addEventListener("navigate", (e) => {
    if (e.destination.sameDocument || e.downloadRequest !== null) return;
    if (new URL(e.destination.url).origin === location.origin) shared.port.postMessage({ type: "returning" });
  });
  if (config.end && (config.end.watch ?? "message") === "message") {
    addEventListener("pagehide", () => shared.port.postMessage({ type: "going" }));
    addEventListener("pageshow", (e) => e.persisted && shared.port.postMessage({ type: "back" }));
  }
  handPort = (to = navigator.serviceWorker.controller) => {
    const { port1, port2 } = new MessageChannel();
    shared.port.postMessage({ type: "sw-port" }, [port2]);
    to.postMessage({ type: "port" }, [port1]);
  };
} else {
  // The service worker is handed a port by the leader alone: at once when a tab becomes
  // the leader, and whenever the worker asks the pages for one. The other tabs ask the
  // leader for its state on a BroadcastChannel.
  const channel = new BroadcastChannel("holder");
  const answer = (type) => (type === "ping-ports" ? holder.pingPorts() : holder.state());
  handPort = async () => {
    if (!holder) return;
    const { active } = await navigator.serviceWorker.ready;
    const { port1, port2 } = new MessageChannel();
    holder.swPort(port2);
    active.postMessage({ type: "port" }, [port1]);
  };
  ask = async (type) => {
    if (holder) return answer(type);
    return new Promise((resolve) => {
      const id = `${config.tab}-${++nextAsk}`;
      asks.set(id, resolve);
      channel.postMessage({ type, ask: id });
    });
  };
  channel.onmessage = async ({ data }) => {
    if (data.state !== undefined) {
      asks.get(data.ask)?.(data.state);
      asks.delete(data.ask);
    } else if (holder) channel.postMessage({ ask: data.ask, state: await answer(data.type) });
  };
  // Held for as long as the tab lives, so the callback never settles: the next tab in the
  // queue is granted it when this one is gone. `?elect=ms` makes a tab queue later.
  const wait = Number(new URL(location.href).searchParams.get("elect") ?? 0);
  setTimeout(() => navigator.locks.request("leader", async () => {
    const [{ Client }, { createHolder }] = await Promise.all([import("/dist/browser.js"), import("/holder.js")]);
    // The package's defaults for a page: an idle limit of 30 minutes.
    holder = createHolder({ makeClient: () => new Client(config.broker, () => config.token), broker: config.broker, token: config.token, me: config.tab, tell });
    // Ending the session as the leader's page goes.
    if (config.end) {
      const on = config.end.on ?? "pagehide";
      const target = on === "visibilitychange" ? document : window;
      target.addEventListener(on, () => {
        if (on !== "visibilitychange" || document.visibilityState === "hidden") holder.end(config.end.how);
      });
    }
    tell("leader", { tab: config.tab });
    handPort();
    return new Promise(() => {});
  }), wait);
}

navigator.serviceWorker.addEventListener("message", ({ data }) => {
  if (data.type === "need-port") handPort();
});
navigator.serviceWorker.startMessages();

const loadedAt = performance.now();
// What a frame of the service might read, to say whether it can.
sessionStorage.setItem("marker", "the page's sessionStorage marker");
localStorage.setItem("marker", "the page's localStorage marker");

const controlledAtLoad = navigator.serviceWorker.controller !== null;
let controlledAt = controlledAtLoad ? 0 : null;
const controlled = new Promise((resolve) => {
  if (controlledAtLoad) resolve();
  navigator.serviceWorker.addEventListener("controllerchange", () => {
    controlledAt ??= performance.now() - loadedAt;
    handPort();
    resolve();
  });
});

async function start() {
  const registration = await navigator.serviceWorker.register("/sw.js", { scope: config.scope });
  if (controlledAtLoad) handPort();
  return registration;
}

const T = "/_zaet/home/http";
const events = new Map();
/** Opens an event stream and keeps what happens to it. */
function eventSource(name, query) {
  const seen = { ticks: 0, opens: 0, errors: 0, last: 0, maxGap: 0, openedAt: 0, firstErrorAt: 0 };
  const source = new EventSource(`${T}/events?${query}`);
  source.onopen = () => {
    seen.opens += 1;
    seen.openedAt ||= Date.now();
    seen.last = Date.now();
  };
  source.onmessage = () => {
    seen.ticks += 1;
    seen.maxGap = Math.max(seen.maxGap, Date.now() - seen.last);
    seen.last = Date.now();
  };
  source.onerror = () => {
    seen.errors += 1;
    seen.firstErrorAt ||= Date.now();
    tell("es-error", { name, afterMs: Date.now() - seen.openedAt, readyState: source.readyState });
  };
  events.set(name, { source, seen });
  return { source, seen };
}

function image(who) {
  return new Promise((resolve) => {
    const img = new Image();
    img.onload = () => resolve(`${img.naturalWidth}x${img.naturalHeight}`);
    img.onerror = () => resolve("error");
    img.src = `${T}/pic.png?who=${who}`;
    document.body.append(img);
  });
}

function video(who) {
  const v = document.createElement("video");
  Object.assign(v, { muted: true, preload: "auto", controls: true, width: 320, src: `${T}/media.webm?who=${who}` });
  document.body.append(v);
  return v;
}
const once = (target, type) => new Promise((r) => target.addEventListener(type, r, { once: true }));

window.p = { config, log, tell, ask, handPort, start, controlled, events, eventSource, image, video, once, T, shared,
  get workerUrl() { return leading ? undefined : workerUrl_; },
  get leader() { return holder !== undefined; },
  get controlledAtLoad() { return controlledAtLoad; },
  get controlledAt() { return controlledAt; },
};
window.dispatchEvent(new Event("p"));
