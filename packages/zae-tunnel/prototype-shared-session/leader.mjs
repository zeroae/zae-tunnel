// PROTOTYPE (throwaway): the questions of README.md with the session held by a leader tab in
// place of a SharedWorker. Question 6, the holder in the background, is in background.mjs.
//
//   HOLDER=leader node run.mjs            every question here, about 5 minutes
//   ONLY=3,4 node leader.mjs              some of them
import { spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { chromium } from "playwright-core";
import { startOrigin, startSetting } from "./setting.mjs";

const { deployment, app } = await startSetting();
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const only = process.env.ONLY?.split(",").map(Number);
const wants = (q) => !only || only.includes(q);
const say = (...args) => console.log(...args.map((a) => (typeof a === "string" ? a : JSON.stringify(a))));
const sessions = () => deployment.asked["/sessions"].length;
const events = (origin, event) => origin.log.filter((e) => e.event === event);
const origins = [];
const origin = async (name, options) => {
  const o = await startOrigin(deployment, name, { holder: "leader", ...options });
  origins.push(o);
  return o;
};

const browser = await chromium.launch();
say(`Chromium ${browser.version()} (Playwright's headless shell); the session held by a leader tab`);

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
/** Two tabs, the first of them the leader. */
async function two(ctx, o) {
  const a = await tab(ctx, o);
  await a.waitForFunction(() => p.leader);
  return [a, await tab(ctx, o)];
}
const state = (page) => page.evaluate(() => p.ask("state"));
const ticks = (page, name) => page.evaluate((n) => ({ ...p.events.get(n).seen, readyState: p.events.get(n).source.readyState }), name);
/** An event stream of each kind, and a `fetch` whose body is read. */
const streaming = (page, who) =>
  page.evaluate(async (who) => {
    p.eventSource("tick", `mode=tick&who=${who}-tick`);
    p.eventSource("quiet", `mode=quiet&who=${who}-quiet`);
    const response = await fetch(`${p.T}/events?mode=tick&who=${who}-fetch`);
    const reader = response.body.getReader();
    window.fetched = { chunks: 0, end: null };
    (async () => {
      for (;;) {
        const { done } = await reader.read();
        if (done) return (window.fetched.end = "done");
        window.fetched.chunks += 1;
      }
    })().catch((e) => (window.fetched.end = `${e.name}: ${e.message}`));
  }, who);
/** A small request, given 10 s: how long it took, or that it had no answer. */
const small = (page) =>
  page.evaluate(async () => {
    const began = performance.now();
    try {
      const response = await fetch(`${p.T}/small`, { signal: AbortSignal.timeout(10_000) });
      await response.text();
      return { status: response.status, ms: Math.round(performance.now() - began) };
    } catch (error) {
      return { error: error.name, ms: Math.round(performance.now() - began) };
    }
  });

async function question(q, text, run) {
  if (!wants(q)) return;
  say(`\n=== L${q}. ${text}`);
  try {
    await run();
  } catch (error) {
    say("FAILED:", error.stack);
  }
}

// ---- The idle stop, in plain Chromium processes with no debugging port ----------------------
const plain = [];
const idle = {};
if (wants(5) && process.env.LONG !== "0") {
  for (const locks of [false, true]) {
    const o = (idle[locks] = await origin(`idle-${locks}`, { locks }));
    const profile = mkdtempSync(join(tmpdir(), "zt-proto-profile-"));
    const child = spawn(chromium.executablePath(), ["--headless=new", "--no-sandbox", "--disable-gpu", "--no-first-run", "--password-store=basic", "--use-mock-keychain", `--user-data-dir=${profile}`, `${o.url}${o.scope}?scenario=idle`], { detached: true, stdio: "ignore" });
    plain.push({ child, profile, began: Date.now() });
  }
}

await question(1, "Two tabs load an image, a <video> and a ticking event stream at once", async () => {
  const o = await origin("l1");
  const ctx = await context();
  await sleep(3000);
  const before = sessions();
  const [a, b] = await two(ctx, o);
  const load = (page, who) =>
    page.evaluate(async (who) => {
      p.eventSource("tick", `mode=tick&who=${who}`);
      const v = p.video(who);
      const [size] = await Promise.all([p.image(who), p.once(v, "loadeddata")]);
      return { leader: p.leader, image: size, video: `${v.videoWidth}x${v.videoHeight}, ${v.duration}s` };
    }, who);
  say("both tabs loaded at once:", await Promise.all([load(a, "a"), load(b, "b")]));
  await sleep(2000);
  say("ticks a, b:", (await ticks(a, "tick")).ticks, (await ticks(b, "tick")).ticks);
  say("state as the follower sees it:", await state(b));
  say("app requests under way:", [...app.active.values()].map((e) => e.url).filter((u) => u.includes("/events") || u.includes("media")));
  say("sessions started:", sessions() - before, "; leaders elected:", events(o, "leader").length);
  say("page errors:", ctx.errors);
  await ctx.close();
});

await question(2, "Close the tab that is not the leader", async () => {
  const o = await origin("l2");
  const ctx = await context();
  const before = sessions();
  const terminated = deployment.asked["/terminate"].length;
  const [a, b] = await two(ctx, o);
  await streaming(a, "l2a");
  await streaming(b, "l2b");
  await sleep(1500);
  say("under way before:", app.under("who=l2"));
  await b.close();
  for (const ms of [200, 3000]) {
    await sleep(ms);
    say(`${ms} ms later:`, app.under("who=l2"));
  }
  const was = (await ticks(a, "tick")).ticks;
  const chunks = await a.evaluate(() => fetched.chunks);
  await sleep(2000);
  say("leader's ticks went on:", (await ticks(a, "tick")).ticks - was, "in 2 s; its fetch chunks:", (await a.evaluate(() => fetched.chunks)) - chunks, "; a new request:", await small(a));
  say("streams the leader counts:", (await state(a)).open, "; sessions:", sessions() - before, "; asked to terminate:", deployment.asked["/terminate"].length - terminated);
  say("page errors:", ctx.errors);
  await ctx.close();
});

await question(2, "Close the only tab, which leads, 20 times with four streams under way", async () => {
  const o = await origin("l2-again", { locks: true });
  const left = [];
  for (let i = 0; i < 20; i += 1) {
    const ctx = await context();
    const page = await tab(ctx, o);
    await page.waitForFunction(() => p.leader);
    await page.evaluate(async (i) => {
      await Promise.all(["tick", "quiet", "tick", "quiet"].map((mode, n) => fetch(`${p.T}/events?mode=${mode}&who=only-${i}-${n}`)));
    }, i);
    await page.close();
    await sleep(1000);
    left.push(app.under(`only-${i}-`).length);
    await ctx.close();
  }
  say("streams still at the app 1 s after the tab closed, per time:", left);
});

for (const locks of [true, false]) await question(3, `Close the leader with streams under way in both tabs (${locks ? "WITH" : "without"} the service worker's watch on the holder's lock)`, async () => {
  const o = await origin(`l3-${locks}`, { locks });
  const ctx = await context();
  const theirs = new Set(deployment.served.keys());
  const terminated = deployment.asked["/terminate"].length;
  const [a, b] = await two(ctx, o);
  await streaming(a, `l3a${locks}`);
  await streaming(b, `l3b${locks}`);
  await sleep(2000);
  say("under way before:", app.under("who=l3"));
  const ticked = (await ticks(b, "tick")).ticks;
  const chunks = await b.evaluate(() => fetched.chunks);
  const before = sessions();
  const at = Date.now();
  await a.close();
  const first = small(b); // asked at once
  await sleep(1000);
  const second = small(b); // and again a second later
  say("follower's request made as the leader closed:", await first, "; one made 1 s later:", await second);
  say("the follower leads:", await b.evaluate(() => p.leader), "; elected", events(o, "leader").at(-1).at - at, "ms after the close; new sessions:", sessions() - before, "asked for", deployment.startsAt.filter((t) => t >= at).map((t) => t - at), "ms after");
  say("1-2 s after: tick ES:", await ticks(b, "tick"), "; fetch:", await b.evaluate(() => fetched), `(had ${chunks})`);
  await sleep(10_000);
  say("12 s after: tick ES:", await ticks(b, "tick"), `(had ${ticked})`);
  say("            quiet ES:", await ticks(b, "quiet"));
  say("            fetch:", await b.evaluate(() => fetched));
  say("requests of the old run still at the app:", app.under("who=l3"));
  say("streams the new leader counts:", (await state(b)).open);
  say("asked to terminate:", deployment.asked["/terminate"].length - terminated, "; agent's sockets of this run's sessions (1 open, 3 closed):", [...deployment.served].filter(([id]) => !theirs.has(id)).map(([, s]) => s.ws.readyState));
  say("worker:", o.log.filter((e) => ["sw-shared-died", "sw-asks-for-port", "sw-got-port", "sw-body-failed", "sw-body-error"].includes(e.event)).map((e) => `${e.at - at}ms ${e.event}${e.path ? ` ${e.path.split("who=")[1] ?? e.path}` : ""}${e.current !== undefined ? ` current=${e.current} unanswered=${e.unanswered}` : ""}`));
  say("page errors:", ctx.errors);
  await ctx.close();
});

await question(4, "Reload the only tab, with a stream under way", async () => {
  for (const locks of [false, true]) {
    const o = await origin(`l4s-${locks}`, { locks });
    const ctx = await context();
    const page = await tab(ctx, o);
    await page.evaluate((w) => p.eventSource("tick", `mode=tick&who=${w}`), `l4s${locks}`);
    await sleep(1000);
    const before = sessions();
    const terminated = deployment.asked["/terminate"].length;
    await page.reload();
    await page.waitForFunction(() => window.p);
    await page.evaluate(async () => {
      await p.start();
      await p.controlled;
    });
    await page.waitForFunction(() => p.leader);
    await sleep(500);
    say(`lock ${locks}: a request after the reload:`, await small(page), "; new sessions:", sessions() - before, "; asked to terminate:", deployment.asked["/terminate"].length - terminated, "; the old stream still at the app:", app.under(`who=l4s${locks}`));
    await ctx.close();
  }
});

await question(4, "An <img> in the markup after a reload, 20 times each", async () => {
  for (const [label, locks, follower] of [["only tab, no lock", false, false], ["only tab, lock", true, false], ["leader with a follower, no lock", false, true], ["leader with a follower, lock", true, true]]) {
    const out = { loaded: 0, broken: 0, pending: 0, reloadedTabLeads: 0 };
    for (let i = 0; i < 20; i += 1) {
      const o = await origin(`lr-${label.replaceAll(/\W/g, "")}-${i}`, { locks });
      const ctx = await context();
      const page = await tab(ctx, o, "?markup");
      await page.waitForFunction(() => p.leader);
      const other = follower ? await tab(ctx, o) : undefined;
      await small(page);
      await page.reload({ waitUntil: "commit" });
      await page.waitForFunction(() => window.p);
      await page.evaluate(() => p.start());
      await sleep(1000);
      out[await page.evaluate(() => {
        const image = document.getElementById("markup");
        return !image.complete ? "pending" : image.naturalWidth ? "loaded" : "broken";
      })] += 1;
      if (await page.evaluate(() => p.leader)) out.reloadedTabLeads += 1;
      if (other && i === 0) say(`${label}: the follower leads after the reload:`, await other.evaluate(() => p.leader));
      await ctx.close();
      o.stop();
    }
    say(`${label}:`, out);
  }
});

for (const locks of [false, true]) await question(5, `The service worker is stopped by force (${locks ? "WITH" : "without"} a Web Lock that tells the other side)`, async () => {
  const o = await origin(`l5-${locks}`, { locks });
  const ctx = await context();
  const [a, b] = await two(ctx, o);
  const dev = await ctx.newCDPSession(a);
  await dev.send("ServiceWorker.enable");
  await streaming(a, `l5a${locks}`);
  await streaming(b, `l5b${locks}`);
  await sleep(1500);
  say("streaming before the stop:", (await state(a)).open);
  const mark = Date.now();
  await dev.send("ServiceWorker.stopAllWorkers");
  await sleep(1000);
  say("worker's socket closed:", events(o, "socket-closed").some((e) => e.from === "sw" && e.at >= mark));
  await sleep(6000);
  for (const [page, who] of [[a, "leader"], [b, "follower"]]) {
    say(`${who}, 7 s after: tick ES:`, await ticks(page, "tick"), "; quiet ES readyState:", (await ticks(page, "quiet")).readyState, "; fetch:", await page.evaluate(() => fetched));
  }
  say("requests still under way at the app:", app.under("who=l5").filter((u) => u.includes(`${locks}-`)));
  say("streams the leader counts as open:", (await state(a)).open);
  say("cancels the leader heard since the stop:", events(o, "shared-stream").filter((e) => e.at >= mark).map((e) => `${e.path} ${e.how}`));
  say("messages to each port of the leader:", await a.evaluate(() => p.ask("ping-ports")), "; port close events:", events(o, "shared-port-closed").length);
  for (const page of [a, b]) await page.evaluate(() => p.events.forEach(({ source }) => source.close()));
  for (const [page, who] of [[a, "leader"], [b, "follower"]]) {
    const times = [];
    for (let i = 0; i < 5; i += 1) {
      await dev.send("ServiceWorker.stopAllWorkers");
      await sleep(300);
      times.push(await small(page));
    }
    say(`first request from the ${who} after a forced stop (start, ask for a port, request):`, times);
  }
  say("ms from the restarted worker's fetch event to the port:", events(o, "sw-got-port").map((e) => Number(e.ms.toFixed(1))));
  say("page errors:", ctx.errors);
  await ctx.close();
});

await question(7, "What it costs, leader tab against SharedWorker, on one run (one machine, loopback: relative numbers)", async () => {
  const [l, s] = [await origin("l7"), await origin("l7-shared", { holder: "shared" })];
  const [lc, sc] = [await context(), await context()];
  const [leader, follower] = await two(lc, l);
  const shared = await tab(sc, s);
  const other = await sc.newPage();
  await other.goto(`${s.url}/plain`);
  const measure = async (url) => {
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
    return { ttfbMs: { p25: f(quantile(times, 0.25)), median: f(quantile(times, 0.5)), p75: f(quantile(times, 0.75)), max: f(quantile(times, 1)) }, MBps16MB: f(quantile(rates, 0.5)) };
  };
  await other.evaluate(async ({ broker, token }) => {
    const { Client } = await import("/dist/browser.js");
    window.service = new Client(broker, () => token).service("home", "http");
  }, { broker: deployment.url, token: await shared.evaluate(() => p.config.token) });
  const paths = [
    ["leader tab, asked by the leader", () => leader.evaluate(measure, "/_zaet/home/http")],
    ["leader tab, asked by a follower", () => follower.evaluate(measure, "/_zaet/home/http")],
    ["SharedWorker", () => shared.evaluate(measure, "/_zaet/home/http")],
    ["fetch stand-in in a page with its own session", () => other.evaluate(measure, null)],
  ];
  for (let round = 1; round <= 4; round += 1) {
    say(`round ${round}${round % 2 ? "" : " (in reverse order)"}`);
    for (const [label, run] of round % 2 ? paths : [...paths].reverse()) say(`  ${label}:`, await run());
  }
  say("page errors:", [...lc.errors, ...sc.errors]);
  await lc.close();
  await sc.close();
});

if (plain.length) {
  const until = Math.max(...plain.map((p) => p.began)) + 75_000;
  await sleep(Math.max(0, until - Date.now()));
  for (const locks of [false, true]) {
    const o = idle[locks];
    say(`\n=== L5. The idle stop in a plain Chromium, no debugging port, one tab that leads (${locks ? "WITH" : "without"} the lock)`);
    say(o.log.filter((e) => e.event.startsWith("idle") || e.event === "sw-shared-died" || (e.from === "sw" && ["socket-open", "socket-closed", "sw-asks-for-port", "sw-got-port"].includes(e.event))).map((e) => `${((e.at - o.log[0].at) / 1000).toFixed(1)}s ${e.from}:${e.event}${e.seconds ? ` ${e.seconds}s` : ""}${e.ms !== undefined ? ` ${Math.round(e.ms)}ms` : ""}`));
  }
  for (const { child, profile } of plain) {
    try {
      process.kill(-child.pid, "SIGKILL");
    } catch {}
    await sleep(200);
    rmSync(profile, { recursive: true, force: true, maxRetries: 3 });
  }
}

await browser.close();
origins.forEach((o) => o.stop());
app.stop();
await deployment.stop();
process.exit(0);
