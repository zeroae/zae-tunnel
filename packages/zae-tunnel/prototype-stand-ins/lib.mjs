// PROTOTYPE (#472). What the drivers share: a Chromium, tabs of one origin, and counting.
import { chromium } from "playwright-core";
import { token } from "../test/stand-in.mjs";
import { startOrigin, startSetting, tap } from "./setting.mjs";

export { tap, token };
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
export const median = (xs) =>
  [...xs].sort((a, b) => a - b)[Math.floor(xs.length / 2)];
export const mb = (b) => (b / 1e6).toFixed(1);

export async function setup(options = {}) {
  const { deployment, app } = await startSetting();
  const origin = await startOrigin(deployment, options);
  const debugPort = 20000 + Math.floor(Math.random() * 20000);
  const browser = await chromium.launch({
    args: [`--remote-debugging-port=${debugPort}`, ...(options.args ?? [])],
  });
  const context = await browser.newContext();
  const logs = [];
  const tab = async (name, { person, shared = true, ...more } = {}) => {
    const page = await context.newPage();
    page.on("pageerror", (e) => logs.push(`${name} pageerror: ${e.message}`));
    page.on(
      "console",
      (m) =>
        (m.type() === "error" || process.env.CONSOLE) &&
        logs.push(`${name} console.${m.type()}: ${m.text()}`),
    );
    page.name = name;
    await page.goto(`${origin.url}/`);
    await page
      .waitForFunction(() => window.T, null, { timeout: 5000 })
      .catch((e) => {
        throw new Error(
          `${e.message} ${logs.join(" | ")} ${origin.requests.join(",")}`,
        );
      });
    if (person !== undefined || more.start) {
      await page.evaluate((o) => T.start(o), {
        broker: deployment.url,
        person,
        shared,
        ...more.start,
      });
    }
    return page;
  };
  const stop = async () => {
    await browser.close();
    origin.stop();
    app.stop();
    await deployment.stop();
  };
  return {
    deployment,
    app,
    origin,
    browser,
    context,
    tab,
    stop,
    logs,
    debugPort,
  };
}

export function report(name, rows) {
  console.log(`\n## ${name}`);
  for (const [k, v] of Object.entries(rows))
    console.log(`- ${k}: ${typeof v === "string" ? v : JSON.stringify(v)}`);
}

/** The heap of the SharedWorker, over the browser's debugging port, as CDP says. */
export async function workerHeap(port) {
  const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  const target = list.find((t) => t.type === "shared_worker");
  if (!target) return undefined;
  const socket = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((r) => (socket.onopen = r));
  const answer = new Promise(
    (r) =>
      (socket.onmessage = ({ data }) => {
        const m = JSON.parse(data);
        if (m.id === 1) r(m.result ?? m);
      }),
  );
  socket.send(JSON.stringify({ id: 1, method: "Runtime.getHeapUsage" }));
  const result = await answer;
  socket.close();
  return result;
}
