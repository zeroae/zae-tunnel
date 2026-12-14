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

/** --serve: the live state, and two tabs' worth of load to watch. */
function live(p) {
  const pre = document.createElement("pre");
  document.body.prepend(pre);
  const button = (label, act) => {
    const b = Object.assign(document.createElement("button"), { textContent: label, onclick: act });
    pre.after(b);
  };
  const who = p.config.tab;
  p.image(who);
  p.video(who);
  p.eventSource("tick", `mode=tick&who=${who}`);
  button("open a quiet event stream", () => p.eventSource(`quiet-${p.events.size}`, `mode=quiet&who=${who}`));
  button("close the event streams", () => p.events.forEach(({ source }) => source.close()));
  button("ask for the service worker to claim (after a hard reload)", async () =>
    (await navigator.serviceWorker.ready).active.postMessage({ type: "claim" }));
  setInterval(async () => {
    const state = await p.ask("state");
    pre.textContent = [
      `this tab: ${p.config.tab}  controlled: ${navigator.serviceWorker.controller !== null}`,
      `session held by SharedWorker ${state.shared}; tabs: ${state.tabs}; ports from the service worker: ${state.swPorts}`,
      `sessions started at the stand-in broker: ${p.server?.sessions}`,
      `service worker starts: ${p.server?.swStarts}; running now: ${p.server?.swRunning}`,
      `this tab's event streams: ${[...p.events].map(([n, { seen, source }]) => `${n}: ${seen.ticks} ticks, ${seen.errors} errors, readyState ${source.readyState}`).join("; ")}`,
      `streams open in the session (${state.open.length}):`,
      ...state.open.map((s) => `  ${s}`),
    ].join("\n");
  }, 1000);
  p.onServer = (server) => (p.server = server);
}

if (scenario) run();
