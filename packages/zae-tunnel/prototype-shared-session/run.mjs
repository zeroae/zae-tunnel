// PROTOTYPE (throwaway): does one shared session serve streams from two tabs and from a
// service worker, in Chromium? See README.md.
//
//   node run.mjs              every question, about 7 minutes
//   node run.mjs --serve      the servers on a fixed port, to watch in your own Chrome
//   ONLY=1,5 LONG=0 node run.mjs      some questions, without the 5-minute runs
import { spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { chromium } from "playwright-core";
import { startOrigin, startSetting } from "./setting.mjs";

const { deployment, app } = await startSetting();

// `HOLDER=leader`: the leader tab holds the session, and its questions are in leader.mjs.
if (process.env.HOLDER === "leader" && !process.argv.includes("--serve")) {
  app.stop();
  await deployment.stop();
  await import("./leader.mjs");
}

if (process.argv.includes("--serve")) {
  // `END=close+keepalive` ends the session as its holder goes (end.mjs says what the words mean).
  const end = process.env.END ? { how: process.env.END } : null;
  const origin = await startOrigin(deployment, "serve", { port: Number(process.env.PORT ?? 8439), locks: !process.env.NO_LOCKS, end });
  console.log(`Open ${origin.url}${origin.scope}?scenario=live in two tabs of Chrome. ${origin.url}${origin.scope}?scenario=live&frame adds the frame. Ctrl-C ends it.`);
  await new Promise(() => {});
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const only = process.env.ONLY?.split(",").map(Number);
const wants = (q) => !only || only.includes(q);
const say = (...args) => console.log(...args.map((a) => (typeof a === "string" ? a : JSON.stringify(a))));
const head = (q, text) => say(`\n=== Q${q}. ${text}`);
const sessions = () => deployment.asked["/sessions"].length;
const events = (origin, event) => origin.log.filter((e) => e.event === event);
const origins = [];
const origin = async (name, options) => {
  const o = await startOrigin(deployment, name, options);
  origins.push(o);
  return o;
};

const browser = await chromium.launch();
say(`Chromium ${browser.version()} (Playwright's headless shell); media file ${app.media} bytes`);
const cdp = await browser.newBrowserCDPSession();
const workers = async (at) =>
  (await cdp.send("Target.getTargets")).targetInfos.filter((t) => t.type.endsWith("_worker") && t.url.startsWith(at.url)).map((t) => t.type);

// ---- The long runs, in plain Chromium processes with no debugging port --------------------
const plain = [];
async function plainChromium(o, scenario) {
  const profile = mkdtempSync(join(tmpdir(), "zt-proto-profile-"));
  const child = spawn(chromium.executablePath(), ["--headless=new", "--no-sandbox", "--disable-gpu", "--no-first-run", "--password-store=basic", "--use-mock-keychain", `--user-data-dir=${profile}`, `${o.url}${o.scope}?scenario=${scenario}`], { detached: true, stdio: "ignore" });
  plain.push({ child, profile });
}
const long = {};
const longBegan = Date.now();
if (process.env.LONG !== "0") {
  if (wants(3)) {
    await plainChromium((long.idle = await origin("idle")), "idle");
    await plainChromium((long.idleLocks = await origin("idle-locks", { locks: true })), "idle");
  }
  if (wants(4)) {
    await plainChromium((long.quiet = await origin("quiet")), "quiet");
    await plainChromium((long.tick = await origin("tick")), "tick");
  }
  if (wants(8)) {
    long.skip = await origin("update-skip");
    long.wait = await origin("update-wait");
    // The first script is served with skipWaiting as each run wants its successor.
    long.skip.skip = true;
    await plainChromium(long.skip, "update");
    await plainChromium(long.wait, "update");
  }
}

// ---- Under Playwright ---------------------------------------------------------------------
async function context() {
  const it = await browser.newContext();
  it.errors = [];
  it.on("page", (page) => {
    page.on("pageerror", (e) => it.errors.push(e.message));
    page.on("console", (m) => m.type() === "error" && it.errors.push(m.text()));
  });
  return it;
}
async function tab(ctx, o, query = "") {
  const page = await ctx.newPage();
  await page.goto(`${o.url}${o.scope}${query}`);
  await page.waitForFunction(() => window.p);
  await page.evaluate(async () => {
    await p.start();
    await p.controlled;
  });
  return page;
}
const state = (page) => page.evaluate(() => p.ask("state"));
const ticks = (page, name) => page.evaluate((n) => ({ ...p.events.get(n).seen, readyState: p.events.get(n).source.readyState }), name);

async function question(q, text, run) {
  if (!wants(q)) return;
  head(q, text);
  try {
    await run();
  } catch (error) {
    say("FAILED:", error.stack);
  }
}

// The last tab of a SharedWorker with extendedLifetime, gone.
let extendedRun;
if (wants(2) && process.env.LONG !== "0") {
  const o = await origin("extended-long", { extended: true });
  const ctx = await context();
  const page = await tab(ctx, o);
  await page.evaluate(async () => (await fetch(`${p.T}/small`)).text());
  await page.close();
  extendedRun = { o, ctx, closedAt: Date.now() };
}

await question(1, "One session in a SharedWorker, two tabs, through the service worker", async () => {
  const o = await origin("q1");
  const ctx = await context();
  await sleep(3000); // the long runs' sessions have started by now
  const before = sessions();
  const [a, b] = [await tab(ctx, o), await tab(ctx, o)];
  const load = (page, who) =>
    page.evaluate(async (who) => {
      p.eventSource("tick", `mode=tick&who=${who}`);
      const v = p.video(who);
      const [size] = await Promise.all([p.image(who), p.once(v, "loadeddata")]);
      return { image: size, video: `${v.videoWidth}x${v.videoHeight}, ${v.duration}s` };
    }, who);
  say("both tabs loaded at once:", await Promise.all([load(a, "a"), load(b, "b")]));
  await sleep(2000);
  say("ticks a, b:", (await ticks(a, "tick")).ticks, (await ticks(b, "tick")).ticks);
  say("SharedWorker's state as tab a sees it:", await state(a));
  say("app requests under way:", [...app.active.values()].map((e) => e.url).filter((u) => !u.includes("long-")));
  say("sessions started:", sessions() - before, "; SharedWorkers started:", events(o, "shared-start").length, "; in it:", events(o, "shared-start")[0]);
  say("workers Chromium lists:", await workers(o));
  say("page errors:", ctx.errors);
  await ctx.close();
});

await question(2, "Closing tabs, and reloading the only one", async () => {
  for (const extended of [false, true]) {
    say(`--- extendedLifetime: ${extended}`);
    const o = await origin(`q2-${extended}`, { extended });
    const ctx = await context();
    const before = sessions();
    const theirs = new Set(deployment.served.keys());
    const [a, b] = [await tab(ctx, o), await tab(ctx, o)];
    for (const [page, who] of [[a, `c2a${extended}`], [b, `c2b${extended}`]]) {
      await page.evaluate((who) => {
        p.eventSource("tick", `mode=tick&who=${who}`);
        p.eventSource("quiet", `mode=quiet&who=${who}`);
      }, who);
    }
    await sleep(1500);
    say("under way before:", app.under("c2"));
    await a.close();
    for (const ms of [200, 3000]) {
      await sleep(ms);
      say(`${ms} ms later, tab a closed:`, app.under("c2"));
    }
    const t = (await ticks(b, "tick")).ticks;
    await sleep(2000);
    say("tab b's ticks went on:", (await ticks(b, "tick")).ticks - t, "in 2 s; a new request from b:", await b.evaluate(async () => (await fetch(`${p.T}/small`)).status));
    const served = () => [...deployment.served].filter(([id]) => !theirs.has(id)).map(([, s]) => s.ws.readyState);
    await b.close();
    await sleep(3000);
    say("3 s after the last tab closed: app requests:", app.under("c2"), "; SharedWorker's socket closed:", events(o, "socket-closed").some((e) => e.from === "shared"), "; workers listed:", await workers(o));
    say("   broker asked to terminate:", deployment.asked["/terminate"].length, "; the agent's WebSocket of this run's session (1 open, 3 closed):", served());
    const c = await tab(ctx, o);
    await c.evaluate(async () => (await fetch(`${p.T}/small`)).text());
    say("a new tab: SharedWorkers started so far:", events(o, "shared-start").length, "; sessions:", sessions() - before);

    // Reload the only tab, with a stream under way.
    await c.evaluate(() => p.eventSource("tick", `mode=tick&who=reload`));
    await sleep(1000);
    const was = { shared: (await state(c)).shared, sessions: sessions() };
    await c.reload();
    await c.waitForFunction(() => window.p);
    await c.evaluate(async () => {
      await p.start();
      await p.controlled;
      await (await fetch(`${p.T}/small`)).text();
    });
    await sleep(1000);
    say("reload of the only tab: SharedWorker", was.shared, "->", (await state(c)).shared, "; new sessions:", sessions() - was.sessions, "; old stream still at the app:", app.under("who=reload"));
    say("page errors:", ctx.errors);
    await ctx.close();
  }
});

await question(2, "Closing the only tab, 20 times, with four streams under way", async () => {
  const o = await origin("q2-again");
  const left = [];
  for (let i = 0; i < 20; i += 1) {
    const ctx = await context();
    const page = await tab(ctx, o);
    await page.evaluate(async (i) => {
      const all = ["tick", "quiet", "tick", "quiet"].map((mode, n) => fetch(`${p.T}/events?mode=${mode}&who=again-${i}-${n}`));
      await Promise.all(all);
    }, i);
    await page.close();
    await sleep(1000);
    left.push(app.under(`again-${i}-`).length);
    await ctx.close();
  }
  say("streams still at the app 1 s after the tab closed, per time:", left);
});

for (const locks of [false, true]) await question(3, `The service worker stops (${locks ? "WITH" : "without"} a Web Lock that tells the other side)`, async () => {
  const o = await origin(`q3-${locks}`, { locks });
  const ctx = await context();
  const page = await tab(ctx, o);
  const dev = await ctx.newCDPSession(page);
  await dev.send("ServiceWorker.enable");
  await page.evaluate(async (locks) => {
    p.eventSource("tick", `mode=tick&who=c3tick-${locks}`);
    p.eventSource("quiet", `mode=quiet&who=c3quiet-${locks}`);
    const response = await fetch(`${p.T}/events?mode=tick&who=c3fetch-${locks}`);
    const reader = response.body.getReader();
    window.fetched = { chunks: 0, end: null };
    (async () => {
      for (;;) {
        const { done } = await reader.read();
        if (done) return (window.fetched.end = "done");
        window.fetched.chunks += 1;
      }
    })().catch((e) => (window.fetched.end = `${e.name}: ${e.message}`));
  }, locks);
  await sleep(1500);
  const sharedWas = await state(page);
  say("streaming before the stop:", sharedWas.open);
  const chunks = await page.evaluate(() => fetched.chunks);
  const mark = Date.now();
  await dev.send("ServiceWorker.stopAllWorkers");
  await sleep(1000);
  say("1 s after stopAllWorkers: worker's socket closed:", events(o, "socket-closed").some((e) => e.from === "sw" && e.at >= mark));
  say("page's fetch: chunks", chunks, "->", await page.evaluate(() => fetched));
  await sleep(6000);
  say("7 s after: tick EventSource:", await ticks(page, "tick"));
  say("           quiet EventSource:", await ticks(page, "quiet"));
  say("requests still under way at the app, of this run:", app.under(`-${locks}`).filter((u) => u.includes("c3")));
  say("streams the SharedWorker counts as open:", (await state(page)).open);
  say("cancels the SharedWorker heard since the stop:", events(o, "shared-stream").filter((e) => e.at >= mark).map((e) => `${e.path} ${e.how}`));
  say("messages to each port of the SharedWorker:", await page.evaluate(() => p.ask("ping-ports")), "; port close events:", events(o, "shared-port-closed").length);

  // Stopped with nothing under way, then asked again.
  await page.evaluate(() => p.events.forEach(({ source }) => source.close()));
  const times = [];
  for (let i = 0; i < 5; i += 1) {
    await dev.send("ServiceWorker.stopAllWorkers");
    await sleep(300);
    times.push(await page.evaluate(async () => {
      const began = performance.now();
      await (await fetch(`${p.T}/small`)).text();
      return Math.round(performance.now() - began);
    }));
  }
  say("first request after a forced stop, ms (start, ask for a port, request):", times);
  say("the restarted worker asked the pages for a port", events(o, "sw-asks-for-port").length, "times; ms from its fetch event to the port:", events(o, "sw-got-port").map((e) => Number(e.ms.toFixed(1))));

  // Does it stop by itself under Playwright?
  await dev.send("ServiceWorker.disable");
  for (const seconds of [40]) {
    const starts = o.swStarts;
    const from = Date.now();
    await sleep(seconds * 1000);
    const closed = events(o, "socket-closed").find((e) => e.from === "sw" && e.at >= from);
    const last = o.log.filter((e) => e.from === "sw" && e.event === "sw-answered").at(-1);
    say(`${seconds} s idle under Playwright: worker stopped:`, closed ? `yes, ${((closed.at - last.at) / 1000).toFixed(1)} s after its last answer` : "no");
    await page.evaluate(async () => (await fetch(`${p.T}/small`)).text());
    say("   starts since:", o.swStarts - starts);
  }
  say("page errors:", ctx.errors);
  await ctx.close();
});

await question(5, "When the worker's body gets cancel()", async () => {
  const o = await origin("q5");
  const ctx = await context();
  const page = await tab(ctx, o);
  const cases = [
    ["quiet EventSource closed", "quiet", `const s = new EventSource(URL_); await new Promise(r => s.onopen = r); await wait(500); s.close();`],
    ["ticking EventSource closed", "tick", `const s = new EventSource(URL_); await new Promise(r => s.onmessage = r); s.close();`],
    ["fetch aborted mid-body (quiet)", "quiet", `const a = new AbortController(); const res = await fetch(URL_, {signal: a.signal}); res.body.getReader().read().catch(() => {}); await wait(500); a.abort();`],
    ["fetch aborted mid-body (ticking)", "tick", `const a = new AbortController(); const res = await fetch(URL_, {signal: a.signal}); const r = res.body.getReader(); await r.read(); a.abort();`],
    ["reader.cancel() (quiet)", "quiet", `const res = await fetch(URL_); await wait(500); await res.body.cancel();`],
    ["abandoned before the answer (quiet, head after 3 s)", "quiet&delay=3000", `const a = new AbortController(); fetch(URL_, {signal: a.signal}).catch(() => {}); await wait(800); a.abort(); await wait(3500);`],
    ["abandoned before the answer (ticking, head after 3 s)", "tick&delay=3000", `const a = new AbortController(); fetch(URL_, {signal: a.signal}).catch(() => {}); await wait(800); a.abort(); await wait(3500);`],
    ["EventSource closed before the answer (head after 3 s)", "quiet&delay=3000", `const s = new EventSource(URL_); await wait(800); s.close(); await wait(3500);`],
    ["abandoned, and the app never answers (10 minutes)", "quiet&delay=600000", `const a = new AbortController(); fetch(URL_, {signal: a.signal}).catch(() => {}); await wait(800); a.abort(); await wait(2000);`],
    ["video removed with its request under way", "media", `const v = document.createElement('video'); v.muted = true; v.preload = 'auto'; v.src = URL_; document.body.append(v); await new Promise(r => v.onloadeddata = r); window.before = 1; v.removeAttribute('src'); v.load(); v.remove();`],
  ];
  for (const [i, [name, query, script]] of cases.entries()) {
    const who = `c5-${i}-`;
    const url = query === "media" ? `/_zaet/home/http/media.webm?who=${who}` : `/_zaet/home/http/events?mode=${query}&who=${who}`;
    const mark = Date.now();
    await page.evaluate(`(async () => { const URL_ = ${JSON.stringify(url)}; const wait = (ms) => new Promise(r => setTimeout(r, ms)); ${script} })()`);
    await sleep(3000);
    const since = o.log.filter((e) => e.at >= mark && e.path?.includes(who));
    say(`${name}:`, {
      cancelInWorker: since.some((e) => e.event === "sw-cancel") ? `${since.find((e) => e.event === "sw-cancel").at - mark} ms after the script began` : false,
      requestSignalAborted: since.some((e) => e.event === "sw-signal-abort"),
      sharedStream: since.filter((e) => e.event === "shared-stream").map((e) => `${e.how}, ${e.bytes} B`),
      heldAtApp: app.under(who).length,
      stillOpenInSession: (await state(page)).open.filter((s) => s.includes(who)),
    });
  }
  // A tab closed, with another that stays so that the SharedWorker lives.
  const other = await tab(ctx, o);
  await page.evaluate(() => {
    p.eventSource("t", "mode=tick&who=c5tab-tick");
    p.eventSource("q", "mode=quiet&who=c5tab-quiet");
  });
  await sleep(1000);
  const mark = Date.now();
  await page.close();
  await sleep(5000);
  const since = o.log.filter((e) => e.at >= mark && e.path?.includes("c5tab"));
  say("tab closed (tick and quiet EventSource):", { cancelInWorker: since.filter((e) => e.event === "sw-cancel").map((e) => e.path), heldAtApp: app.under("c5tab"), sharedStream: since.filter((e) => e.event === "shared-stream").map((e) => `${e.path} ${e.how}`), stillOpen: (await state(other)).open });
  say("page errors:", ctx.errors);
  await ctx.close();
});

await question(6, "<video> seeks through the worker's 206", async () => {
  const o = await origin("q6");
  const ctx = await context();
  const page = await tab(ctx, o);
  const mark = app.seen.length;
  const seen = await page.evaluate(async () => {
    const v = p.video("c6");
    await p.once(v, "loadedmetadata");
    const out = [{ duration: v.duration, seekable: v.seekable.length && v.seekable.end(0) }];
    await new Promise((r) => setTimeout(r, 2000));
    for (const to of [50, 10, 35]) {
      const buffered = [...Array(v.buffered.length)].map((_, i) => `${v.buffered.start(i).toFixed(1)}-${v.buffered.end(i).toFixed(1)}`);
      const began = performance.now();
      v.currentTime = to;
      await p.once(v, "seeked");
      const ms = Math.round(performance.now() - began);
      await v.play();
      await new Promise((r) => setTimeout(r, 700));
      v.pause();
      out.push({ to, bufferedBefore: buffered, ms, nowAt: Number(v.currentTime.toFixed(2)), error: v.error?.message ?? null });
    }
    return out;
  });
  say("video:", seen);
  say("Range headers the app saw:", app.seen.slice(mark).filter((e) => e.url.includes("who=c6")).map((e) => e.range));
  say("statuses the worker answered:", events(o, "sw-answered").map((e) => e.status));
  say("page errors:", ctx.errors);
  await ctx.close();
});

for (const locks of [false, true]) await question(7, `The first load, an ordinary reload and a hard reload (${locks ? "WITH" : "without"} the liveness lock)`, async () => {
  const o = await origin(`q7-${locks}`, { locks });
  const ctx = await context();
  const page = await ctx.newPage();
  const firstLoad = async (label) => {
    await page.waitForFunction(() => window.p);
    const seen = await page.evaluate(async () => {
      const atLoad = navigator.serviceWorker.controller !== null;
      const began = performance.now();
      await p.start();
      await Promise.race([p.controlled, new Promise((r) => setTimeout(r, 3000))]);
      const msToControl = Math.round(performance.now() - began);
      const image = document.getElementById("markup");
      if (image && !image.complete) await Promise.race([p.once(image, "load"), p.once(image, "error"), new Promise((r) => setTimeout(r, 5000))]);
      return { controlledAtLoad: atLoad, controlled: navigator.serviceWorker.controller !== null, msToControl, markupImage: !image.complete ? "still pending after 5 s" : `${image.naturalWidth} px wide` };
    });
    say(label, seen, "missed at the page's server:", o.missed.splice(0));
  };
  await page.goto(`${o.url}${o.scope}?markup`);
  await firstLoad("first load:");
  await page.reload({ waitUntil: "commit" });
  await firstLoad("ordinary reload of the only tab:");
  say("   worker:", o.log.filter((e) => ["sw-shared-died", "sw-asks-for-port", "sw-got-port"].includes(e.event)).map((e) => ({ event: e.event, ...e, at: undefined, from: undefined, id: undefined, sw: undefined, version: undefined })));
  const dev = await ctx.newCDPSession(page);
  const loaded = page.waitForEvent("load");
  await dev.send("Page.reload", { ignoreCache: true });
  await loaded;
  await firstLoad("hard reload (DevTools' ignoreCache, as Shift+reload):");
  say("a fetch under the prefix then:", await page.evaluate(async () => (await fetch(`${p.T}/small`)).status));
  const taken = await page.evaluate(async () => {
    const registration = await navigator.serviceWorker.ready;
    const began = performance.now();
    registration.active.postMessage({ type: "claim" });
    await Promise.race([p.controlled, new Promise((r) => setTimeout(r, 3000))]);
    const ms = performance.now() - began;
    const status = (await fetch(`${p.T}/small`)).status;
    return { controlled: navigator.serviceWorker.controller !== null, ms: Math.round(ms), fetchStatus: status };
  });
  say("after asking the worker to claim:", taken);
  say("page errors:", ctx.errors.filter((e) => !e.includes("404")));
  await ctx.close();
});

await question(7, "An ordinary reload of the only tab, with an <img> in the markup, 20 times each", async () => {
  for (const [label, options] of [["no lock", {}], ["liveness lock", { locks: true }], ["extendedLifetime", { extended: true }], ["lock and extendedLifetime", { locks: true, extended: true }]]) {
    const out = { loaded: 0, broken: 0, pending: 0 };
    for (let i = 0; i < 20; i += 1) {
      const o = await origin(`r-${label.replaceAll(" ", "")}-${i}`, options);
      const ctx = await context();
      const page = await tab(ctx, o, "?markup");
      await page.evaluate(async () => (await fetch(`${p.T}/small`)).text());
      await page.reload({ waitUntil: "commit" });
      await page.waitForFunction(() => window.p);
      await page.evaluate(() => p.start());
      await sleep(1000);
      out[await page.evaluate(() => {
        const image = document.getElementById("markup");
        return !image.complete ? "pending" : image.naturalWidth ? "loaded" : "broken";
      })] += 1;
      await ctx.close();
      o.stop();
    }
    say(`${label}:`, out);
  }
});

// The quiet stream under Playwright, for comparison with the plain process.
let attached;
if (wants(4) && process.env.LONG !== "0") {
  const o = await origin("quiet-pw");
  const ctx = await context();
  const page = await tab(ctx, o);
  await page.evaluate(() => p.eventSource("quiet", "mode=quiet&who=long-quiet-pw"));
  attached = { o, page, ctx, began: Date.now() };
}

// ---- The long runs' results ---------------------------------------------------------------
if (Object.keys(long).length > 0 || attached || extendedRun) {
  const until = Math.max(longBegan + 340_000, attached ? attached.began + 320_000 : 0, extendedRun ? extendedRun.closedAt + 320_000 : 0);
  say(`\n(waiting ${Math.round((until - Date.now()) / 1000)} s for the long runs)`);
  await sleep(Math.max(0, until - Date.now()));
  app.poke();
  await sleep(11_000);
}
const rel = (o, e) => ((e.at - o.log[0].at) / 1000).toFixed(1);
const timeline = (o, names) => o.log.filter((e) => names(e)).map((e) => `${rel(o, e)}s ${e.from}:${e.event}${e.state ? ` ${e.state}` : ""}${e.version ? ` v${e.version}` : ""}${e.id && e.from === "sw" ? ` ${e.id}` : ""}${e.ms !== undefined ? ` ${Math.round(e.ms)}ms` : ""}${e.how ? ` ${e.how}` : ""}${e.seconds ? ` ${e.seconds}s` : ""}${e.afterMs !== undefined ? ` after ${(e.afterMs / 1000).toFixed(1)}s` : ""}`);

for (const name of ["idle", "idleLocks"]) {
  if (!long[name]) continue;
  head(3, `Idle stop in a plain Chromium process, no debugging port (${name === "idle" ? "without" : "WITH"} the liveness lock)`);
  say(timeline(long[name], (e) => e.event.startsWith("idle") || e.event === "shared-sw-died" || (e.from === "sw" && ["socket-open", "socket-closed", "sw-asks-for-port", "sw-got-port"].includes(e.event))));
}
if (extendedRun) {
  head(2, "extendedLifetime: true, the last tab closed");
  const closed = extendedRun.o.log.find((e) => e.from === "shared" && e.event === "socket-closed");
  say("SharedWorker ended:", closed ? `${((closed.at - extendedRun.closedAt) / 1000).toFixed(1)} s after the last tab` : `not after ${((Date.now() - extendedRun.closedAt) / 1000).toFixed(0)} s`);
  await extendedRun.ctx.close();
}
for (const name of ["quiet", "tick"]) {
  if (!long[name]) continue;
  head(4, `The ${name} event stream, plain Chromium, ${((Date.now() - longBegan) / 1000).toFixed(0)} s`);
  const last = events(long[name], "tick-report").at(-1);
  say("last report from the page:", last?.events);
  say("worker starts:", long[name].swStarts, "; worker stopped:", events(long[name], "socket-closed").some((e) => e.from === "sw"), "; answered:", events(long[name], "sw-answered").length, "; errors:", events(long[name], "es-error").length, "; at the app:", app.under(`long-${name}`).filter((u) => !u.includes("pw")));
}
if (attached) {
  head(4, `The quiet event stream under Playwright, ${((Date.now() - attached.began) / 1000).toFixed(0)} s`);
  say(await ticks(attached.page, "quiet"), "; worker stopped:", events(attached.o, "socket-closed").some((e) => e.from === "sw"));
  await attached.ctx.close();
}
for (const name of ["skip", "wait"]) {
  if (!long[name]) continue;
  const o = long[name];
  head(8, `An update of the worker's file, ${name === "skip" ? "with skipWaiting()" : "without skipWaiting()"}, an event stream under way`);
  say(timeline(o, (e) => ["bump", "update-found", "update-state", "update-controllerchange", "update-new-request", "es-error", "sw-asks-for-port", "shared-stream", "sw-start"].includes(e.event) || (e.from === "sw" && e.event === "socket-closed") || e.event === "sw-answered"));
  say("last report from the page:", events(o, "tick-report").at(-1));
  say("requests at the app:", app.seen.filter((e) => e.url.includes(`long-${o.name}`)).map((e) => ({ openedAt: ((e.at - o.log[0].at) / 1000).toFixed(1), closedAt: e.closed ? ((e.closed - o.log[0].at) / 1000).toFixed(1) : "still open" })));
}
for (const { child, profile } of plain) {
  try {
    process.kill(-child.pid, "SIGKILL");
  } catch {}
  await sleep(200);
  rmSync(profile, { recursive: true, force: true, maxRetries: 3 });
}

await question(9, "What the hand-off costs (one machine, loopback, Playwright attached: relative numbers)", async () => {
  const o = await origin("q9");
  const ctx = await context();
  const through = await tab(ctx, o);
  const other = await ctx.newPage();
  await other.goto(`${o.url}/plain`);
  const measure = async (url, prefix) => {
    const get = url ? (path) => fetch(url + path, { cache: "no-store" }) : (path) => window.service.fetch(path);
    const quantile = (all, q) => [...all].sort((a, b) => a - b)[Math.floor(q * (all.length - 1))];
    for (let i = 0; i < 10; i += 1) await (await get(`/small?w${i}`)).arrayBuffer();
    const times = [];
    for (let i = 0; i < 100; i += 1) {
      const began = performance.now();
      const reader = (await get(`/small?${i}`)).body.getReader();
      await reader.read();
      times.push(performance.now() - began);
      while (!(await reader.read()).done);
    }
    const rates = [];
    for (let i = 0; i < 7; i += 1) {
      const began = performance.now();
      const reader = (await get(`/big/16000000?${i}`)).body.getReader();
      let length = 0;
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        length += value.length;
      }
      if (length !== 16000000) throw new Error(`short: ${length}`);
      rates.push(16 / ((performance.now() - began) / 1000));
    }
    const f = (n) => Number(n.toFixed(2));
    return { ttfbMs: { min: f(quantile(times, 0)), p25: f(quantile(times, 0.25)), median: f(quantile(times, 0.5)), p75: f(quantile(times, 0.75)), p95: f(quantile(times, 0.95)), max: f(quantile(times, 1)) }, MBps16MB: { min: f(quantile(rates, 0)), median: f(quantile(rates, 0.5)), max: f(quantile(rates, 1)) } };
  };
  await other.evaluate(async ({ broker, token }) => {
    const { Client } = await import("/dist/browser.js");
    window.service = new Client(broker, () => token).service("home", "http");
  }, { broker: deployment.url, token: (await through.evaluate(() => p.config.token)) });
  for (let round = 1; round <= 2; round += 1) {
    say(`round ${round}`);
    say("  service worker -> SharedWorker:", await through.evaluate(measure, "/_zaet/home/http"));
    say("  fetch stand-in in a page with its own session:", await other.evaluate(measure, null));
    say("  test app directly (cross-origin, no tunnel):", await other.evaluate(measure, app.url));
  }
  say("page errors:", ctx.errors);
  await ctx.close();
});

await browser.close();
origins.forEach((o) => o.stop());
app.stop();
await deployment.stop();
process.exit(0);
