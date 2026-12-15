// PROTOTYPE (throwaway): the service worker's scope is `/`, so the SharedWorker's script is
// inside it. What the worker is asked about, and whether anything waits on itself. See
// README.md, "A scope of `/`".
//
//   node scope.mjs          HOLDERS=shared,leader by default
import { chromium } from "playwright-core";
import { startOrigin, startSetting } from "./setting.mjs";

const { deployment, app } = await startSetting();
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const browser = await chromium.launch(process.env.CHANNEL ? { channel: process.env.CHANNEL } : {});
console.log(`Chromium ${browser.version()}`);

for (const holder of (process.env.HOLDERS ?? "shared,leader").split(",")) {
  const o = await startOrigin(deployment, `scope-${holder}`, { holder, locks: true, logAll: true });
  const ctx = await browser.newContext();
  const errors = [];
  ctx.on("page", (page) => {
    page.on("pageerror", (e) => errors.push(e.message));
    page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  });
  const tab = async () => {
    const page = await ctx.newPage();
    await page.goto(`${o.url}/`);
    await page.waitForFunction(() => window.p);
    await page.evaluate(async () => {
      await p.start();
      await p.controlled;
    });
    return page;
  };
  /** Question 1 again: the image, the video and a ticking event stream, within 15 s. */
  const load = (page, who) =>
    page.evaluate(async (who) => {
      const began = performance.now();
      const all = (async () => {
        const { seen } = p.eventSource(`tick-${who}`, `mode=tick&who=${who}`);
        const v = p.video(who);
        const [size] = await Promise.all([p.image(who), p.once(v, "loadeddata")]);
        while (seen.ticks < 2) await new Promise((r) => setTimeout(r, 100));
        return { image: size, video: `${v.videoWidth}x${v.videoHeight}`, ticks: seen.ticks };
      })();
      const got = await Promise.race([all, new Promise((r) => setTimeout(() => r("NOT DONE in 15 s"), 15_000))]);
      return { ...(typeof got === "string" ? { got } : got), ms: Math.round(performance.now() - began), workerAt: navigator.serviceWorker.controller?.scriptURL.split("/").pop() };
    }, who);
  const clients = (page) =>
    page.evaluate(async () => {
      const { port1, port2 } = new MessageChannel();
      const got = new Promise((r) => (port1.onmessage = (e) => r(e.data)));
      (await navigator.serviceWorker.ready).active.postMessage({ type: "clients" }, [port2]);
      return (await got).map((c) => `${c.type} ${new URL(c.url).pathname}`);
    });
  /** The requests the worker was asked about since `from` that no page's tag made. */
  const asked = (from) => {
    const seen = o.log.filter((e) => e.event === "sw-fetch" && e.at >= from && !e.url.startsWith("/_zaet/"));
    return [...new Set(seen.map((e) => `${e.method} ${e.url.replace(deployment.url, "broker").replace(/\?broker=.*/, "?…")} [${e.destination || "fetch"}, ${e.mode}] by ${e.client ? `${e.client.type} ${new URL(e.client.url).pathname}` : e.resultingClientId ? "(a navigation or worker starting)" : "(no client)"}`))];
  };
  const step = async (label, run) => {
    const from = Date.now();
    o.arrived.length = 0;
    const got = await run();
    await sleep(1000);
    console.log(`\n--- ${holder}: ${label}`);
    for (const [name, value] of Object.entries(got)) console.log(`  ${name}: ${JSON.stringify(value)}`);
    console.log(`  the worker's fetch events outside the prefix:`);
    for (const line of asked(from)) console.log(`    ${line}`);
    console.log(`  WebSockets among them: ${o.log.filter((e) => e.event === "sw-fetch" && e.at >= from && /^wss?:/.test(e.url)).length}`);
  };

  let a;
  let b;
  await step("first load, no worker yet; two tabs, question 1", async () => {
    a = await tab();
    b = await tab();
    const loads = await Promise.all([load(a, "a"), load(b, "b")]);
    return { a: loads[0], b: loads[1], clients: await clients(a), holdersStarted: o.log.filter((e) => e.event === "shared-start" || e.event === "leader").length, sessions: o.sessions.size };
  });
  await step("every tab closed, then one opened: the holder starts with the worker already there", async () => {
    await a.close();
    await b.close();
    await sleep(1000);
    a = await tab();
    return { a: await load(a, "again"), clients: await clients(a), sessions: o.sessions.size };
  });
  const dev = await ctx.newCDPSession(a);
  await dev.send("ServiceWorker.enable");
  await step("the service worker stopped, and the session ended at the device: the next request needs the broker", async () => {
    await a.evaluate(() => p.events.forEach(({ source }) => source.close()));
    await dev.send("ServiceWorker.stopAllWorkers");
    deployment.terminateSessions();
    await sleep(500);
    return { a: await load(a, "stopped"), sessions: o.sessions.size };
  });
  await step("every tab closed, the service worker stopped, then one opened", async () => {
    b = await ctx.newPage();
    await b.goto(`${o.url}/plain`);
    const d = await ctx.newCDPSession(b);
    await d.send("ServiceWorker.enable");
    await a.close();
    await sleep(500);
    await d.send("ServiceWorker.stopAllWorkers");
    await b.close();
    await sleep(500);
    a = await tab();
    return { a: await load(a, "cold"), clients: await clients(a), sessions: o.sessions.size };
  });
  console.log(`  page errors: ${JSON.stringify(errors)}`);
  await ctx.close();
}
await browser.close();
app.stop();
await deployment.stop();
process.exit(0);
