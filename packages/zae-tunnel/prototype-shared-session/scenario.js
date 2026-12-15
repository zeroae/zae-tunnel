// PROTOTYPE. What a tab does by itself, where no driver is attached to the browser (the
// long runs in a plain Chromium process), and the live panel of --serve.
const scenario = new URL(location.href).searchParams.get("scenario");

async function run() {
  const p = window.p;
  const registration = await p.start();
  await p.controlled;
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const snapshot = () => Object.fromEntries([...p.events].map(([n, { source, seen }]) => [n, { ...seen, sinceLast: Date.now() - seen.last, readyState: source.readyState }]));
  const every = () => setInterval(async () => p.tell("tick-report", { events: snapshot(), controller: navigator.serviceWorker.controller?.scriptURL }), 10_000);

  if (scenario === "live") return live(p);
  if (scenario === "told") return told(p);
  if (scenario === "lifecycle") return lifecycle(p);
  if (scenario === "bg") return background(p);
  if (scenario === "quiet" || scenario === "tick") {
    p.eventSource(scenario, `mode=${scenario}&who=long-${p.config.name}`);
    every();
  } else if (scenario === "idle") {
    const get = async () => (await fetch(`${p.T}/small`)).text();
    await get();
    for (const seconds of [20, 40]) {
      await p.tell("idle-begin", { seconds });
      await sleep(seconds * 1000);
      const began = performance.now();
      await get();
      await p.tell("idle-end", { seconds, ms: performance.now() - began });
    }
    await p.tell("idle-done");
  } else if (scenario === "update") {
    p.eventSource("tick", `mode=tick&who=long-${p.config.name}`);
    await sleep(3000);
    const watch = (w) => w.addEventListener("statechange", () => p.tell("update-state", { state: w.state }));
    registration.addEventListener("updatefound", () => { p.tell("update-found"); watch(registration.installing); });
    navigator.serviceWorker.addEventListener("controllerchange", () => p.tell("update-controllerchange"));
    await p.tell("bump");
    await sleep(500);
    await registration.update();
    await p.tell("update-called");
    every();
    await sleep(2000);
    const began = performance.now();
    await (await fetch(`${p.T}/small`)).text();
    await p.tell("update-new-request", { ms: performance.now() - began });
  }
}

/**
 * background.mjs: the first tab holds the session (it leads, or is a tab of a page whose
 * SharedWorker does) and opens the second, as a new tab that hides it or as a window of its
 * own. The second runs a ticking event stream and a request every 3 s.
 */
async function background(p) {
  const query = new URL(location.href).searchParams;
  if (query.get("role") === "holder") {
    while (p.config.holder === "leader" && !p.leader) await new Promise((r) => setTimeout(r, 100));
    window.open(`${p.config.scope}?scenario=bg&role=load`, "_blank", query.get("open") === "window" ? "popup,width=600,height=500" : "");
    // A chain of timers, which a browser throttles in a hidden page: its largest gap shows
    // whether this one was.
    let last = Date.now();
    let reported = 0;
    let gap = 0;
    const chain = () => {
      const now = Date.now();
      gap = Math.max(gap, now - last);
      last = now;
      if (now - reported >= 10_000) {
        reported = now;
        p.tell("bg-holder", { visibility: document.visibilityState, leader: Boolean(p.leader), timerGap: gap });
      }
      setTimeout(chain, 1000);
    };
    document.addEventListener("visibilitychange", () => p.tell("bg-visibility", { visibility: document.visibilityState }));
    chain();
    return;
  }
  const { seen, source } = p.eventSource("tick", `mode=tick&who=bg-${p.config.name}`);
  const requests = { done: 0, failed: 0, slowest: 0 };
  const request = async () => {
    const began = performance.now();
    try {
      await (await fetch(`${p.T}/small`, { signal: AbortSignal.timeout(120_000) })).text();
      requests.done += 1;
    } catch {
      requests.failed += 1;
    }
    requests.slowest = Math.max(requests.slowest, Math.round(performance.now() - began));
    setTimeout(request, 3000);
  };
  request();
  setInterval(() => p.tell("bg-load", {
    visibility: document.visibilityState,
    leader: Boolean(p.leader),
    ticks: seen.ticks,
    maxGap: Math.max(seen.maxGap, seen.last ? Date.now() - seen.last : 0),
    errors: seen.errors,
    readyState: source.readyState,
    requests: { ...requests },
  }), 10_000);
}

/** end.mjs with PLAIN=1: the tab does what the server tells it, with no debugger attached. */
function told(p) {
  if (new URL(location.href).searchParams.has("spare") && performance.getEntriesByType("navigation")[0].type === "navigate") window.open("about:blank", "_blank", "noopener");
  p.onCommand = async ({ cmd, tag }) => {
    if (cmd === "close") window.close();
    else if (cmd === "reload") location.reload();
    else if (cmd === "open") window.open(`${p.config.scope}?markup&scenario=told`, "_blank");
    else if (cmd === "streams") await Promise.all(["tick", "quiet", "tick", "quiet"].map((mode, n) => fetch(`${p.T}/events?mode=${mode}&who=${tag}-${n}`)));
    else if (cmd === "image") {
      const image = document.getElementById("markup");
      p.tell("image", { state: !image.complete ? "pending" : image.naturalWidth ? "loaded" : "broken" });
    }
  };
  p.tell("ready");
}

/**
 * freeze.mjs: every tab says each second that it runs; the one in front (`role=front`) also
 * runs a ticking event stream and sends a request each second, whatever became of the last.
 */
function lifecycle(p) {
  const role = new URL(location.href).searchParams.get("role");
  for (const type of ["freeze", "resume"]) document.addEventListener(type, () => p.tell(type, { role }));
  document.addEventListener("visibilitychange", () => p.tell("visibility", { role, visibility: document.visibilityState }));
  p.tell("lifecycle-ready", { role, visibility: document.visibilityState, wasDiscarded: document.wasDiscarded });
  let timers = 0;
  setInterval(() => (timers += 1), 100);
  const front = role === "front" ? p.eventSource("tick", `mode=tick&who=front-${p.config.name}`) : undefined;
  let n = 0;
  setInterval(async () => {
    p.tell("alive", {
      role, timers, visibility: document.visibilityState, leader: Boolean(p.leader),
      ...(front ? { ticks: front.seen.ticks, errors: front.seen.errors, readyState: front.source.readyState } : {}),
    });
    if (!front) return;
    const sent = { n: ++n, sentAt: Date.now() };
    try {
      const response = await fetch(`${p.T}/small?n=${sent.n}`);
      await response.text();
      p.tell("answer", { role, ...sent, status: response.status, ms: Date.now() - sent.sentAt });
    } catch (error) {
      p.tell("answer", { role, ...sent, error: error.name, ms: Date.now() - sent.sentAt });
    }
  }, 1000);
}

/** --serve: the live state, and two tabs' worth of load to watch. */
function live(p) {
  document.body.style.cssText = "margin:12px;font:15px/1.45 system-ui,sans-serif;background:#fff;color:#111";
  const pre = document.createElement("pre");
  pre.id = "panel";
  pre.style.cssText = "margin:0 0 8px;padding:10px 12px;border:2px solid #246;border-radius:6px;background:#f3f6fb;font:14px/1.45 ui-monospace,monospace;white-space:pre-wrap";
  const bar = document.createElement("div");
  bar.style.marginBottom = "8px";
  document.body.prepend(pre, bar);
  const button = (label, act) => bar.append(Object.assign(document.createElement("button"), { textContent: label, onclick: act }), " ");
  const who = p.config.tab;
  p.image(who);
  p.video(who);
  p.eventSource("tick", `mode=tick&who=${who}`);
  if (new URL(location.href).searchParams.has("frame")) {
    // The service's own document under the prefix, with relative URLs only (setting.mjs).
    const frame = Object.assign(document.createElement("iframe"), { src: "/_zaet/home/http/frame.html" });
    frame.style.cssText = "display:block;width:100%;height:430px;border:3px solid #a70;border-radius:6px";
    bar.after(frame);
  }
  button("open a quiet event stream", () => p.eventSource(`quiet-${p.events.size}`, `mode=quiet&who=${who}`));
  button("open a ticking event stream", () => p.eventSource(`tick-${p.events.size}`, `mode=tick&who=${who}`));
  button("close the event streams", () => p.events.forEach(({ source }) => source.close()));
  button("ask for the service worker to claim (after a hard reload)", async () =>
    (await navigator.serviceWorker.ready).active.postMessage({ type: "claim" }));
  const began = Date.now();
  const markup = () => {
    const image = document.getElementById("markup");
    if (!image) return undefined;
    if (!image.complete) return `STILL PENDING after ${Math.round((Date.now() - began) / 1000)} s`;
    return image.naturalWidth ? `loaded (${image.naturalWidth}x${image.naturalHeight})` : "BROKEN";
  };
  const show = async () => {
    // With no leader, or a dead one, the question has no answer: say so instead of waiting.
    const state = await Promise.race([p.ask("state"), new Promise((r) => setTimeout(r, 700))]);
    const holder = p.config.holder === "leader"
      ? `LEADER TAB ${state?.shared ?? "?"}${p.leader ? " (this tab)" : " (another tab)"}`
      : `SharedWorker ${state?.shared ?? "?"}`;
    pre.textContent = [
      `this tab: ${who}   controlled by the service worker: ${navigator.serviceWorker.controller !== null}`,
      `SESSION HELD BY: ${holder}`,
      `tabs connected: ${state?.tabs ?? "?"}   streams open in the session: ${state?.open.length ?? "?"}   ports from the service worker: ${state?.swPorts ?? "?"}`,
      `sessions started at the stand-in broker: ${p.server?.sessions}   still live: ${p.server?.live}   streams held at the service: ${p.server?.held}`,
      `service worker: started ${p.server?.swStarts} time(s), running now: ${p.server?.swRunning}`,
      markup() === undefined ? undefined : `<img> in the markup: ${markup()}`,
      `this tab's event streams: ${[...p.events].map(([n, { seen, source }]) => `${n}: ${seen.ticks} ticks, ${seen.errors} errors, ${["CONNECTING", "OPEN", "CLOSED"][source.readyState]}`).join("; ")}`,
      ...(state?.open ?? []).map((s) => `  ${s}`),
    ].filter((line) => line !== undefined).join("\n");
  };
  setInterval(show, 1000);
  p.onServer = (server) => (p.server = server);
}

if (scenario) run();
