// PROTOTYPE (throwaway): does a request sent from `pagehide` reach the broker? A page with no
// holder and no session, under Playwright: with no service worker, with one that lets the
// request go by, with one that sends it itself, and with one that has a static route which
// takes the broker's requests past it. 5 times each. See README.md.
import http from "node:http";
import { chromium } from "playwright-core";
import { TOKEN } from "../test/stand-in.mjs";

// Every request for `/terminate` that reaches the stand-in, preflights too.
const seen = [];
const emit = http.Server.prototype.emit;
http.Server.prototype.emit = function (name, request, ...rest) {
  if (name === "request" && request.url === "/terminate") seen.push(request.method);
  return emit.call(this, name, request, ...rest);
};
const { startOrigin, startSetting } = await import("./setting.mjs");
const { deployment, app } = await startSetting();
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const browser = await chromium.launch();

const json = { authorization: `Bearer ${TOKEN}`, "content-type": "application/json" };
const kinds = {
  "keepalive, preflighted": { keepalive: true, headers: json },
  "keepalive, no token, no preflight": { keepalive: true, headers: { "content-type": "text/plain" } },
  "no keepalive, preflighted": { headers: json },
  "sendBeacon (no token)": null,
};
for (const worker of process.env.WORKERS?.split(",") ?? ["none", "lets it go by", "sends it", "routes it past"]) {
  const o = await startOrigin(deployment, "unload", { sendTerminate: worker === "sends it", network: worker === "routes it past" ? deployment.url : "" });
  for (const [label, init] of Object.entries(kinds)) {
    for (const action of ["reload", "navigate", "close"]) {
      for (const warm of [false, true]) {
        if (warm && init === null) continue;
        const got = [];
        for (let i = 0; i < 5; i += 1) {
          const ctx = await browser.newContext();
          const page = await ctx.newPage();
          await page.goto(`${o.url}/plain`);
          if (worker !== "none") {
            await page.evaluate(async () => {
              await navigator.serviceWorker.register("/sw.js");
              if (!navigator.serviceWorker.controller) await new Promise((r) => navigator.serviceWorker.addEventListener("controllerchange", r));
            });
          }
          await page.evaluate(async ({ url, init, warm }) => {
            // A call just before, which leaves the preflight's answer cached for its 5 s.
            if (warm) await fetch(url, { method: "POST", ...init, body: "{}" }).catch(() => {});
            addEventListener("pagehide", () => (init ? void fetch(url, { method: "POST", ...init, body: '{"session":"none"}' }) : navigator.sendBeacon(url, "{}")));
          }, { url: `${deployment.url}/terminate`, init, warm });
          seen.length = 0;
          if (action === "reload") await page.reload();
          else if (action === "navigate") await page.goto(`${o.url}/plain?again`);
          else await page.close({ runBeforeUnload: true });
          await sleep(1500);
          got.push(`${seen.filter((m) => m === "OPTIONS").length}/${seen.filter((m) => m === "POST").length}`);
          await ctx.close();
        }
        console.log(`service worker ${worker} | ${label}${warm ? ", preflight cached" : ""} | ${action} | preflights/POSTs: ${got.join(" ")}`);
      }
    }
  }
  o.stop();
}
await browser.close();
app.stop();
await deployment.stop();
process.exit(0);
