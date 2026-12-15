// PROTOTYPE (throwaway): a document of the service's in a frame under the prefix, what it can
// reach, what the worker knows of a root-relative request from it, and redirects. See
// README.md, "A frame under the prefix".
//
//   node frame.mjs              Playwright's headless shell
//   CHANNEL=chromium node frame.mjs     the full Chromium, --headless=new
import { chromium } from "playwright-core";
import { startOrigin, startSetting } from "./setting.mjs";

const { deployment, app } = await startSetting();
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const browser = await chromium.launch(process.env.CHANNEL ? { channel: process.env.CHANNEL } : {});
console.log(`Chromium ${browser.version()}${process.env.CHANNEL ? `, channel ${process.env.CHANNEL}` : " (headless shell)"}`);
const only = process.env.ONLY?.split(",");
const wants = (part) => !only || only.includes(part);
const PREFIX = "/_zaet/home/http";

async function open(holder = "shared") {
  const o = await startOrigin(deployment, "frame", { holder, locks: true, logAll: true });
  const ctx = await browser.newContext();
  const page = await ctx.newPage();
  await page.goto(`${o.url}/`);
  await page.waitForFunction(() => window.p);
  await page.evaluate(async () => {
    await p.start();
    await p.controlled;
    await (await fetch(`${p.T}/small`)).text();
  });
  const stop = async () => (await ctx.close(), o.stop());
  return { o, ctx, page, stop };
}
/** Puts a frame in the page and waits for its `load`, or 8 s. */
const addFrame = (page, src, sandbox) =>
  page.evaluate(async ({ src, sandbox }) => {
    document.querySelector("iframe")?.remove();
    const frame = document.createElement("iframe");
    frame.name = "f";
    if (sandbox !== null) frame.setAttribute("sandbox", sandbox);
    frame.src = src;
    Object.assign(frame.style, { width: "600px", height: "300px" });
    const loaded = new Promise((r) => (frame.onload = () => r(true)));
    document.body.append(frame);
    return Promise.race([loaded, new Promise((r) => setTimeout(() => r(false), 8000))]);
  }, { src, sandbox });
const frameOf = (page) => page.frames().find((f) => f !== page.mainFrame());
const swFetches = (o, from) => o.log.filter((e) => e.event === "sw-fetch" && e.at >= from);
const short = (e, o) => ({
  url: e.url, mode: e.mode, destination: e.destination, referrer: e.referrer.replace(o.url, ""), clientId: e.clientId ? "set" : "", resultingClientId: e.resultingClientId ? "set" : "",
  "clients.get(clientId).url": e.client ? e.client.url.replace(o.url, "") : e.client,
});

if (wants("sandbox")) {
  for (const holder of ["shared", "leader"]) {
    for (const sandbox of holder === "leader" ? [null] : [null, "allow-scripts", "allow-scripts allow-same-origin", "allow-scripts allow-forms", "allow-scripts allow-same-origin allow-forms"]) {
      const { o, page, stop } = await open(holder);
      o.missed.length = 0;
      const seenFrom = app.seen.length;
      const from = Date.now();
      const loaded = await addFrame(page, `${PREFIX}/frame.html`, sandbox);
      await sleep(5500);
      const frame = frameOf(page);
      let inside;
      try {
        inside = await frame.evaluate(() => ({ facts: window.facts ?? null, ticks: window.frameTicks?.(), picture: document.getElementById("pic") && [document.getElementById("pic").complete, document.getElementById("pic").naturalWidth], url: location.href }));
      } catch (error) {
        inside = { error: error.message.split("\n")[0] };
      }
      const fromPage = await page.evaluate(() => {
        try {
          return `the page reads the frame's document, title "${document.querySelector("iframe").contentDocument.title}"`;
        } catch (error) {
          return `the page cannot read the frame's document (${error.name})`;
        }
      });
      // The form's post, which navigates the frame.
      let posted;
      try {
        await frame.locator("button").click({ timeout: 2000 });
        await sleep(1500);
        posted = await frameOf(page).evaluate(() => `${location.pathname}: ${document.getElementById("posted")?.textContent ?? document.title}`);
      } catch (error) {
        posted = error.message.split("\n")[0];
      }
      console.log(`\n--- ${holder}; <iframe sandbox=${JSON.stringify(sandbox)}>; load event: ${loaded}`);
      for (const [k, v] of Object.entries(inside.facts ?? {})) console.log(`  ${k}: ${v}`);
      console.log("  <img> [complete, naturalWidth]:", JSON.stringify(inside.picture), "; event stream ticks:", inside.ticks, "; location:", inside.url?.replace(o.url, "") ?? inside.error);
      console.log("  " + fromPage);
      console.log("  form post:", posted);
      console.log("  reached the service, through the tunnel:", JSON.stringify([...new Set(app.seen.slice(seenFrom).map((e) => e.url.split("&")[0]))]));
      console.log("  under the prefix but arrived at the page's own server:", JSON.stringify([...new Set(o.missed)]));
      console.log("  the worker was asked about, under the prefix:", JSON.stringify(swFetches(o, from).filter((e) => e.url.startsWith(PREFIX)).map((e) => `${e.method} ${e.url.slice(PREFIX.length).split("&")[0]} ${e.destination || "fetch"}`)));
      await stop();
    }
  }
}

if (wants("root")) {
  for (const referrer of [null, "no-referrer", "origin"]) {
    const { o, page, stop } = await open();
    await addFrame(page, `${PREFIX}/frame.html${referrer ? `?referrer=${referrer}` : ""}`, null);
    const frame = frameOf(page);
    await frame.waitForFunction(() => window.factsDone);
    const from = Date.now();
    const ask = (tag) =>
      frameOf(page).evaluate(async (tag) => {
        const img = new Image();
        img.src = `/assets/${tag}.png`;
        await fetch(`/assets/${tag}.json`).catch(() => {});
        const style = document.createElement("link");
        Object.assign(style, { rel: "stylesheet", href: `/assets/${tag}.css` });
        document.head.append(style);
      }, tag);
    await ask("x");
    await sleep(800);
    await frameOf(page).evaluate(() => history.pushState(null, "", "/elsewhere-by-pushState"));
    await ask("after-pushState");
    await sleep(800);
    await frameOf(page).evaluate(() => history.replaceState(null, "", "/_zaet/home/http/frame.html"));
    // A link and a form of the document that lead to a root-relative URL: navigations.
    await frameOf(page).evaluate(() => {
      const a = Object.assign(document.createElement("a"), { href: "/assets/link.html", textContent: "go" });
      document.body.append(a);
      a.click();
    });
    await sleep(1500);
    console.log(`\n--- root-relative URLs from a frame whose document was answered with referrer-policy ${referrer ?? "(none)"}`);
    for (const e of swFetches(o, from).filter((e) => e.url.startsWith("/assets/"))) console.log("  ", JSON.stringify(short(e, o)));
    console.log("   arrived at the page's server:", JSON.stringify(o.arrived.filter((u) => u.startsWith("/assets/"))));
    await stop();
  }
}

if (wants("redirect")) {
  const { o, page, stop } = await open();
  const hops = (from) => swFetches(o, from).filter((e) => e.url.startsWith(PREFIX)).map((e) => `${e.method} ${e.url.slice(PREFIX.length)}`);
  const redirects = (from) => o.log.filter((e) => e.event === "sw-redirect" && e.at >= from).map((e) => `${e.status} ${e.from} -> ${e.to.replace(o.url, "")}`);
  const frameNow = async () => {
    const frame = frameOf(page);
    try {
      return await frame.evaluate(async () => {
        const img = document.querySelector("img");
        await new Promise((r) => setTimeout(r, 300));
        return { at: location.href, shows: (document.getElementById("landed") ?? document.getElementById("main-message") ?? document.body).textContent.trim().slice(0, 90), relativeImg: img ? img.naturalWidth : undefined };
      });
    } catch (error) {
      return { at: frame.url(), shows: error.message.split("\n")[0] };
    }
  };
  for (const kind of ["root", "relative", "absolute", "elsewhere"]) {
    console.log(`\n--- a redirect whose Location is ${kind}`);
    const run = async (label, act) => {
      const from = Date.now();
      const elsewhere = app.wentElsewhere.length;
      const got = await act();
      await sleep(700);
      console.log(`  ${label}:`, JSON.stringify(got).replaceAll(o.url, ""));
      console.log(`      the worker rewrote: ${JSON.stringify(redirects(from))}; hops it was asked about: ${JSON.stringify(hops(from))}${app.wentElsewhere.length > elsewhere ? "; REACHED the other origin" : ""}`);
    };
    for (const status of [302, 301]) {
      if (status === 301 && kind !== "root") continue;
      await run(`frame navigation, ${status}`, async () => {
        await addFrame(page, `${PREFIX}/go/${kind}/${status}`, null);
        await sleep(300);
        return frameNow();
      });
    }
    await run("<img>", () => page.evaluate((src) => new Promise((resolve) => {
      const img = new Image();
      img.onload = () => resolve(`loaded, ${img.naturalWidth} px`);
      img.onerror = () => resolve("error");
      img.src = src;
      document.body.append(img);
    }), `${PREFIX}/go/${kind}/302?to=pic`));
    await run("fetch", () => page.evaluate(async (url) => {
      try {
        const r = await fetch(url);
        return { status: r.status, redirected: r.redirected, url: r.url, body: (await r.text()).slice(0, 40) };
      } catch (error) {
        return `${error.name}: ${error.message}`;
      }
    }, `${PREFIX}/go/${kind}/302`));
    for (const status of [303, 307]) {
      await run(`form post, ${status}`, async () => {
        await addFrame(page, `${PREFIX}/frame.html`, null);
        await frameOf(page).evaluate((action) => {
          const form = document.getElementById("form");
          form.action = action;
          form.requestSubmit();
        }, `go/${kind}/${status}`);
        await sleep(1500);
        return frameNow();
      });
    }
  }
  console.log("\n--- no slash after the service's name");
  let from = Date.now();
  await addFrame(page, "/_zaet/home/http", null);
  await frameOf(page).waitForFunction(() => window.factsDone);
  await sleep(1000);
  console.log("  frame at", (await frameOf(page).evaluate(() => location.href)).replace(o.url, ""), "; relative <img> naturalWidth:", await frameOf(page).evaluate(() => document.getElementById("pic").naturalWidth), "; event stream ticks:", await frameOf(page).evaluate(() => window.frameTicks()));
  console.log("  the worker was asked about:", JSON.stringify(swFetches(o, from).filter((e) => e.url.startsWith("/_zaet/")).map((e) => `${e.method} ${e.url.split("&")[0]}`)));
  console.log("  fetch of it with a query:", JSON.stringify(await page.evaluate(async () => {
    const r = await fetch("/_zaet/home/http?q=1");
    return { status: r.status, redirected: r.redirected, url: r.url.replace(location.origin, "") };
  })));
  await stop();
}

await browser.close();
app.stop();
await deployment.stop();
process.exit(0);
