// PROTOTYPE (throwaway): the screenshots in README.md, of the page that `--serve` serves.
//
//   node shots.mjs
import { mkdirSync, statSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";
import { startOrigin, startSetting } from "./setting.mjs";

const OUT = fileURLToPath(new URL("./screenshots/", import.meta.url));
mkdirSync(OUT, { recursive: true });
const { deployment, app } = await startSetting();
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const browser = await chromium.launch();
const origins = [];
async function setting(name, holder, locks) {
  const o = await startOrigin(deployment, name, { holder, locks });
  origins.push(o);
  const ctx = await browser.newContext({ viewport: { width: 1100, height: 800 } });
  return { o, ctx };
}
/** A tab of the live page, once its image and video are there. */
async function tab({ o, ctx }, query = "") {
  const page = await ctx.newPage();
  await page.goto(`${o.url}${o.scope}?scenario=live${query}`);
  await loaded(page);
  return page;
}
const loaded = (page) =>
  page.waitForFunction(() => {
    const video = document.querySelector("video");
    return video?.readyState >= 2 && [...document.images].every((i) => i.complete) && document.getElementById("panel")?.textContent.includes("ticks");
  }, undefined, { timeout: 20_000 });
async function shot(page, name, wait = 2500) {
  await page.bringToFront();
  await sleep(wait);
  await page.screenshot({ path: `${OUT}${name}.png` });
  console.log(name, `${Math.round(statSync(`${OUT}${name}.png`).size / 1000)} KB`);
}

for (const holder of ["shared", "leader"]) {
  const s = await setting(`shot-${holder}`, holder, true);
  const a = await tab(s);
  const b = await tab(s);
  await shot(a, `${holder}-two-tabs-a`);
  await shot(b, `${holder}-two-tabs-b`);
  if (holder === "shared") {
    await b.close();
    await shot(a, "shared-one-tab-closed");
  } else {
    await a.close();
    await shot(b, "leader-took-over", 6000);
    await b.getByRole("button", { name: "open a ticking event stream" }).click();
    await shot(b, "leader-took-over-new-stream");
  }
  await s.ctx.close();
}

for (const locks of [false, true]) {
  const s = await setting(`shot-reload-${locks}`, "shared", locks);
  const page = await s.ctx.newPage();
  await page.goto(`${s.o.url}${s.o.scope}?scenario=live&markup`);
  // The first load is not controlled: its tag goes to the page's server.
  await sleep(3000);
  await page.reload({ waitUntil: "commit" });
  await sleep(6000);
  await shot(page, `shared-reload-${locks ? "with-lock" : "no-lock"}`);
  await s.ctx.close();
}

{
  const s = await setting("shot-stop", "shared", true);
  const page = await tab(s);
  const dev = await s.ctx.newCDPSession(page);
  await dev.send("ServiceWorker.enable");
  await sleep(2000);
  await dev.send("ServiceWorker.stopAllWorkers");
  await shot(page, "shared-sw-stopped");
  await page.getByRole("button", { name: "open a ticking event stream" }).click();
  await shot(page, "shared-sw-recovered");
  await s.ctx.close();
}

await browser.close();
origins.forEach((o) => o.stop());
app.stop();
await deployment.stop();
process.exit(0);
