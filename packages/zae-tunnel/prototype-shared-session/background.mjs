// PROTOTYPE (throwaway): question 6 of the leader tab, the holder in the background. Plain
// Chromium with no debugging port, headed on an X server (`xvfb-run -a node background.mjs`)
// or, with HEADLESS=1, `--headless=new`. SECONDS=400 by default. See README.md.
import { spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { chromium } from "playwright-core";
import { startOrigin, startSetting } from "./setting.mjs";

const { deployment, app } = await startSetting();
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const seconds = Number(process.env.SECONDS ?? 400);
const runs = [];
for (const holder of ["leader", "shared"]) {
  for (const open of ["tab", "window"]) {
    const o = await startOrigin(deployment, `bg-${holder}-${open}`, { holder, locks: true });
    const profile = mkdtempSync(join(tmpdir(), "zt-proto-profile-"));
    const headless = process.env.HEADLESS ? ["--headless=new"] : [];
    const child = spawn(chromium.executablePath(), [...headless, "--no-sandbox", "--disable-gpu", "--no-first-run", "--no-default-browser-check", "--disable-popup-blocking", "--password-store=basic", "--use-mock-keychain", `--user-data-dir=${profile}`, `${o.url}${o.scope}?scenario=bg&role=holder&open=${open}`], { detached: true, stdio: "ignore" });
    runs.push({ o, holder, open, child, profile });
    await sleep(2000);
  }
}
console.log(`${process.env.HEADLESS ? "--headless=new" : "headed, on an X server"}; ${seconds} s`);
await sleep(seconds * 1000);
for (const { o, holder, open, child, profile } of runs) {
  const holders = o.log.filter((e) => e.event === "bg-holder");
  const loads = o.log.filter((e) => e.event === "bg-load");
  const last = loads.at(-1);
  console.log(`\n--- held by ${holder === "leader" ? "the leader tab" : "a SharedWorker"}; the first tab ${open === "tab" ? "HIDDEN behind the second" : "in front, in a window of its own"}`);
  console.log("first tab:", JSON.stringify({ visibility: [...new Set(holders.map((e) => e.visibility))], lastVisibility: holders.at(-1)?.visibility, leads: holders.at(-1)?.leader, reports: holders.length, largestTimerGapMs: holders.at(-1)?.timerGap, lastReportAtS: holders.length ? Math.round((holders.at(-1).at - o.log[0].at) / 1000) : null }));
  console.log("second tab:", JSON.stringify(last && { visibility: [...new Set(loads.map((e) => e.visibility))], leads: last.leader, reports: loads.length, ticks: last.ticks, largestTickGapMs: last.maxGap, errors: last.errors, readyState: last.readyState, ...last.requests, lastReportAtS: Math.round((last.at - o.log[0].at) / 1000) }));
  try {
    process.kill(-child.pid, "SIGKILL");
  } catch {}
  await sleep(200);
  rmSync(profile, { recursive: true, force: true, maxRetries: 3 });
  o.stop();
}
app.stop();
await deployment.stop();
process.exit(0);
