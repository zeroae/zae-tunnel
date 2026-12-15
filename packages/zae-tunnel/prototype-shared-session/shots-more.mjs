// PROTOTYPE (throwaway): the screenshots of the frame and of a frozen leader.
//
//   node shots-more.mjs
import { writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";
import { launch } from "./chrome.mjs";
import { startOrigin, startSetting } from "./setting.mjs";

const OUT = fileURLToPath(new URL("./screenshots/", import.meta.url));
const { deployment, app } = await startSetting();
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const keep = setInterval(() => {}, 1000);

{
  const o = await startOrigin(deployment, "shot-frame", { locks: true });
  const browser = await chromium.launch();
  const page = await (await browser.newContext({ viewport: { width: 1100, height: 900 } })).newPage();
  await page.goto(`${o.url}${o.scope}?scenario=live&frame`);
  await sleep(1000);
  // The page's first load is not controlled: the frame is asked for again once it is.
  await page.reload();
  const frame = () => page.frames().find((f) => f !== page.mainFrame());
  for (let i = 0; i < 100 && !(await frame()?.evaluate(() => window.factsDone).catch(() => false)); i += 1) await sleep(200);
  await sleep(4000);
  await page.screenshot({ path: `${OUT}frame-under-the-prefix.png` });
  await browser.close();
  o.stop();
}

{
  const o = await startOrigin(deployment, "shot-frozen", { holder: "leader", locks: true });
  const url = `${o.url}${o.scope}?scenario=live`;
  const c = await launch("about:blank");
  const first = await c.attach((t) => t.type === "page");
  await first.send("Page.navigate", { url });
  await sleep(2500);
  const { targetId } = await c.send("Target.createTarget", { url });
  await sleep(4000);
  const second = await c.attach((t) => t.targetId === targetId);
  await second.send("Emulation.setDeviceMetricsOverride", { width: 1100, height: 800, deviceScaleFactor: 1, mobile: false });
  await first.send("Page.setWebLifecycleState", { state: "frozen" });
  await sleep(12_000);
  // A tag asked for now waits for as long as the leader is frozen.
  await second.evaluate(`(() => {
    const note = document.createElement("div");
    note.style.cssText = "margin:8px 0;padding:8px 12px;border:2px solid #a30;border-radius:6px;font:14px ui-monospace,monospace";
    document.body.querySelector("pre").after(note);
    const began = Date.now();
    const img = new Image();
    img.src = "/_zaet/home/http/pic.png?who=while-frozen";
    setInterval(() => (note.textContent = "the leader tab was frozen " + Math.round((Date.now() - began) / 1000 + 12) + " s ago; an <img> asked for by this tab " + Math.round((Date.now() - began) / 1000) + " s ago: " + (img.complete ? "answered" : "STILL PENDING")), 500);
  })()`);
  await sleep(20_000);
  const { data } = await second.send("Page.captureScreenshot", {});
  writeFileSync(`${OUT}leader-frozen-follower.png`, Buffer.from(data, "base64"));
  await c.stop();
  o.stop();
}

clearInterval(keep);
app.stop();
await deployment.stop();
process.exit(0);
