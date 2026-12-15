// PROTOTYPE (#472). What the drivers share: a Chromium, tabs of one origin, and counting.
import { chromium } from "playwright-core";
import { startOrigin, startSetting, tap } from "./setting.mjs";
import { token } from "../test/stand-in.mjs";

export { token, tap };
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
export const median = (xs) => [...xs].sort((a, b) => a - b)[Math.floor(xs.length / 2)];
export const mb = (b) => (b / 1e6).toFixed(1);

export async function setup(options = {}) {
  const { deployment, app } = await startSetting();
  const origin = await startOrigin(deployment, options);
  const browser = await chromium.launch({ args: options.args ?? [] });
  const context = await browser.newContext();
  const logs = [];
  const tab = async (name, { person, shared = true, ...more } = {}) => {
    const page = await context.newPage();
    page.on("pageerror", (e) => logs.push(`${name} pageerror: ${e.message}`));
    page.on("console", (m) => (m.type() === "error" || process.env.CONSOLE) && logs.push(`${name} console.${m.type()}: ${m.text()}`));
    page.name = name;
    await page.goto(`${origin.url}/`);
    await page.waitForFunction(() => window.T, null, { timeout: 5000 }).catch((e) => { throw new Error(`${e.message} ${logs.join(" | ")} ${origin.requests.join(",")}`); });
    if (person !== undefined || more.start) {
      await page.evaluate((o) => T.start(o), { broker: deployment.url, person, shared, ...more.start });
    }
    return page;
  };
  const stop = async () => {
    await browser.close();
    origin.stop();
    app.stop();
    await deployment.stop();
  };
  return { deployment, app, origin, browser, context, tab, stop, logs };
}

export function report(name, rows) {
  console.log(`\n## ${name}`);
  for (const [k, v] of Object.entries(rows)) console.log(`- ${k}: ${typeof v === "string" ? v : JSON.stringify(v)}`);
}
