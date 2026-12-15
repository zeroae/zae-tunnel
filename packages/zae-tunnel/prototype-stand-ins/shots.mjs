// PROTOTYPE (#472). The screenshots: two tabs of one person, side by side, before and after a sign-out.
import { writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { setup, sleep } from "./lib.mjs";

const OUT = fileURLToPath(new URL("./screenshots/", import.meta.url));
const s = await setup();
try {
  const open = async (name, person, shared = true) => {
    const page = await s.context.newPage();
    await page.setViewportSize({ width: 560, height: 300 });
    await page.goto(
      `${s.origin.url}/?broker=${encodeURIComponent(s.deployment.url)}&person=${person}&name=${name}&demo=1${shared ? "" : "&shared=0"}`,
    );
    return page;
  };
  const a = await open("A", "alice");
  const b = await open("B", "alice");
  const c = await open("C", "bob");
  await sleep(2500);
  const pair = async (file, title, pages, caption) => {
    const imgs = [];
    for (const p of pages) imgs.push((await p.screenshot()).toString("base64"));
    const page = await s.context.newPage();
    await page.setViewportSize({ width: 1760, height: 380 });
    await page.setContent(
      `<body style="margin:0;background:#ddd;font:14px system-ui"><div style="padding:8px 12px;font-weight:600">${title}</div><div style="display:flex;gap:12px;padding:0 12px">${imgs.map((i, n) => `<div><div style="font-size:12px;color:#444;padding:2px 0">${caption[n]}</div><img src="data:image/png;base64,${i}" style="border:1px solid #888;display:block"></div>`).join("")}</div>`,
    );
    writeFileSync(`${OUT}${file}`, await page.screenshot());
    await page.close();
  };
  const caps = ["tab A (alice)", "tab B (alice)", "tab C (bob)"];
  await pair(
    "before-sign-out.png",
    "Before: two tabs of alice and one of bob, each with a WebSocket over the SharedWorker. Alice has one session; bob has one.",
    [a, b, c],
    caps,
  );
  await a.evaluate(() => T.signOut());
  await sleep(2000);
  await pair(
    "after-sign-out.png",
    "After alice signs out in tab A: tab B was told, its WebSocket ended, and alice's session ended at once. Bob's tab goes on.",
    [a, b, c],
    caps,
  );
} catch (e) {
  console.log("FAILED", e);
}
console.log(s.logs);
await s.stop();
process.exit(0);
