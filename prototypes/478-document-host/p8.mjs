// Point 8: workers stopped with a report open, a new release of the two files, the app's page closed while a wrapper tab stays.
// node p8.mjs [runs=10]
import { launch, startLab, openApp, reportFrame, reportUp, wait, until } from "./lab.mjs";
const runs = +(process.argv[2] ?? 10); const med = (a) => a.slice().sort((x, y) => x - y)[Math.floor(a.length / 2)];
async function world(opts = {}) {
  const lab = await startLab(); const b = await launch(); const ctx = await b.newContext();
  const page = await ctx.newPage(); const cdp = await ctx.newCDPSession(page); const versions = new Map();
  cdp.on("ServiceWorker.workerVersionUpdated", (e) => e.versions.forEach((v) => versions.set(v.versionId, v))); await cdp.send("ServiceWorker.enable");
  const app = await openApp(lab, ctx, { cfg: { docs: lab.docs("site"), ...(opts.cfg ?? {}) } });
  const stop = async (which) => { let n = 0; for (const v of [...versions.values()]) { if (v.runningStatus === "running" && which.some((w) => v.scriptURL.includes(w))) { await cdp.send("ServiceWorker.stopWorker", { versionId: v.versionId }).catch(() => {}); n++; } } await wait(300); return n; };
  return { lab, b, ctx, app, cdp, versions, stop };
}
const nextLink = async (host, name) => { const f = () => reportFrame(host, name); const t0 = Date.now(); await f().click("#sub", { timeout: 4000 }); const ok = await until(async () => { try { return f().url().includes("/sub/page.html") && await f().evaluate(() => document.readyState === "complete" && getComputedStyle(document.querySelector("h1")).color === "rgb(1, 2, 3)" && !!window.APP_RAN); } catch { return false; } }, 8000, 20); return { ok: !!ok, ms: Date.now() - t0 }; };

console.log(`=== a worker stopped (CDP ServiceWorker.stopWorker) with a report open, then the next link: ${runs} runs each`);
for (const [label, which] of [["only the worker at the document host", ["/_zaet-host/sw.js"]], ["only the app's own worker", ["/sw-app.js"]], ["both", ["/_zaet-host/sw.js", "/sw-app.js"]]]) {
  const r = []; for (let i = 0; i < runs; i++) {
    const w = await world(); await w.app.evaluate(() => show("/_zaet/desk/files/index.html")); await reportUp(w.app);
    const stopped = await w.stop(which); const needBefore = await w.app.evaluate(() => window.needPort || 0); const pp = w.lab.S.events.length;
    const link = await nextLink(w.app); const part = await reportFrame(w.app).evaluate(async () => { const x = await fetch("/app.js?again"); return x.status; }).catch(() => "ERR");
    // a document that is new to the app: its navigation goes through the app's worker
    await w.app.evaluate(() => show("/_zaet/desk/files/sub/page.html", "f2")); const second = await until(async () => { const f = w.app.frames().find((x) => x.url().includes("/sub/page.html") && /^[a-z2-7]{52}\./.test(new URL(x.url()).hostname)); try { return f && await f.evaluate(() => !!window.APP_RAN); } catch { return false; } }, 8000);
    const after = await w.app.evaluate(() => window.needPort || 0);
    r.push({ stopped, link, part, askedTheAppPage: after - needBefore, second: !!second, wrapperGaveRelayPort: w.lab.S.events.slice(pp).filter((e) => e.ev === "gave-the-relay-a-new-port").length }); await w.b.close(); await w.lab.close();
  }
  console.log(`  stopped ${label} (workers stopped per run: ${[...new Set(r.map((x) => x.stopped))].join("/")}): next link worked ${r.filter((x) => x.link.ok).length}/${runs}, ms ${r.map((x) => x.link.ms).join(",")} (median ${med(r.map((x) => x.link.ms))}) | next part (fetch) status ${[...new Set(r.map((x) => x.part))].join("/")} | the app's page was asked for a new port (by the app's worker): ${r.map((x) => x.askedTheAppPage).join(",")} | the wrapper was asked for a new port (by the relay, for the worker at the document host): ${r.map((x) => x.wrapperGaveRelayPort).join(",")} | a new report opened by the app afterwards worked ${r.filter((x) => x.second).length}/${runs}`);
}

console.log("=== a stop in the middle of a stream, once (30 chunks of 1 KiB)");
{ const w = await world(); await w.app.evaluate(() => show("/_zaet/desk/files/index.html")); await reportUp(w.app);
  const reading = reportFrame(w.app).evaluate(async () => { let c = 0, err = null; try { const res = await fetch("stream.bin?n=60&t=" + Math.random()); const rd = res.body.getReader(); for (;;) { const x = await rd.read(); if (x.done) break; c++; } } catch (e) { err = e.name + ": " + e.message; } return { chunks: c, err }; });
  await wait(500); await w.stop(["/_zaet-host/sw.js"]); console.log("  stop of the worker at the document host:", JSON.stringify(await Promise.race([reading, wait(8000).then(() => "HUNG")])));
  console.log("  the next link afterwards:", JSON.stringify(await nextLink(w.app))); await w.b.close(); await w.lab.close(); }

console.log("=== a new release of the two files while a report is open, once");
{ const w = await world(); await w.app.evaluate(() => show("/_zaet/desk/files/index.html")); await reportUp(w.app);
  const ver = () => reportFrame(w.app).evaluate(() => new Promise((res) => { navigator.serviceWorker.addEventListener("message", function f(e) { if (e.data?.type === "version") { navigator.serviceWorker.removeEventListener("message", f); res(e.data.version); } }); navigator.serviceWorker.controller.postMessage({ type: "version" }); setTimeout(() => res("no answer"), 2000); }));
  console.log("  version of the worker that controls the open report before:", await ver());
  await fetch(`${w.lab.A}/__control?sw=v2`); const relay = w.app.frames().find((f) => f.url().includes("/_zaet-host/relay.html"));
  const marks = { docHits: w.lab.S.docHits.length };
  await relay.evaluate(() => reg.update()); await wait(800);
  console.log("  after the relay asked for an update (the browser checks the file on its own too: on a navigation in scope, and every 24 hours at the latest): the controller of the open report is", await ver(), "| server of the document host was asked for", JSON.stringify(w.lab.S.docHits.slice(marks.docHits).map((h) => h.path)));
  const need0 = await w.app.evaluate(() => window.needPort || 0); const pEv = w.lab.S.events.length;
  console.log("  the open report goes on: a part by fetch:", await reportFrame(w.app).evaluate(async () => (await fetch("style.css?after-release")).status).catch((e) => "ERR " + e.message), "| the next link:", JSON.stringify(await nextLink(w.app)), "| the new worker had no port, so it asked the page for one:", JSON.stringify(w.lab.S.events.slice(pEv).filter((e) => e.ev === "gave-the-app-worker-a-port").length === 0 ? "(the wrapper's relay answered via need-port)" : "?"));
  console.log("  the relay page that is open is still the old file (a page is not replaced by a release): its relay code version is unchanged; a new wrapper loads the new one");
  await w.b.close(); await w.lab.close(); }

console.log("=== the app's page closed while a wrapper tab stays open, once");
{ const w = await world(); await w.app.evaluate(() => { const a = document.createElement("a"); a.id = "open"; a.href = "/_zaet/desk/files/index.html"; a.target = "_blank"; a.textContent = "x"; document.body.append(a); });
  const [tab] = await Promise.all([w.ctx.waitForEvent("page"), w.app.click("#open")]); await reportUp(tab); await w.app.close(); await wait(500);
  console.log("  app's page closed. Pages at the app's origin left:", w.ctx.pages().filter((p) => p.url().startsWith("http://a.localhost")).length, "(the wrapper tab)");
  console.log("  the next link in the tab:", JSON.stringify(await nextLink(tab)));
  await w.stop(["/_zaet-host/sw.js", "/sw-app.js"]); console.log("  both workers stopped, then the next link (back, then sub again):", await (async () => { await reportFrame(tab).click("#back"); await wait(500); return JSON.stringify(await nextLink(tab)); })());
  // a second tab for a document, with no app page: the app's worker has no port and asks the pages that exist
  const t2 = await w.ctx.newPage(); await t2.goto(`${w.lab.A}/_zaet/desk/files/index.html`); const ok2 = await reportUp(t2);
  console.log("  a new tab opened at /_zaet/desk/files/index.html with only the wrapper tab around (the app's worker restarted, it asked the pages for a port):", ok2 ? "shown at the document host" : "FAILED: " + JSON.stringify(await t2.evaluate(() => document.body.innerText.slice(0, 80))));
  await w.b.close(); await w.lab.close(); }
console.log("=== no page of the app at all, once: a worker that is registered, a new tab opens a report URL");
{ const lab = await startLab(); const b = await launch(); const ctx = await b.newContext(); const app = await openApp(lab, ctx, { cfg: { docs: lab.docs("site"), portWait: 1500 } }); await app.close(); await wait(300);
  let t = await ctx.newPage(); let t0 = Date.now(); let resp = await t.goto(`${lab.A}/_zaet/desk/files/index.html`);
  console.log("  the worker still holds the port of the page that closed (its SharedWorker is gone): status", resp?.status(), "after", Date.now() - t0, "ms | page says:", JSON.stringify(await t.evaluate(() => document.body.innerText.slice(0, 90))));
  t0 = Date.now(); resp = await t.goto(`${lab.A}/_zaet/desk/files/index.html`);
  console.log("  the next request (the worker dropped the port; no page can give a new one): status", resp?.status(), "after", Date.now() - t0, "ms | page says:", JSON.stringify(await t.evaluate(() => document.body.innerText.slice(0, 90))));
  await b.close(); await lab.close(); }
