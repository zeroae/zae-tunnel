// Point 2: how the worker learns that an answer is HTML before it chooses, and what the device sees.
// node p2.mjs [runs=10]
import { launch, startLab, openApp, reportFrame, reportUp, wait, until } from "./lab.mjs";
const runs = +(process.argv[2] ?? 10); const delay = 40;
const med = (a) => a.slice().sort((x, y) => x - y)[Math.floor(a.length / 2)];
const timeFirstDoc = async (decide) => {
  const lab = await startLab({ deviceDelay: delay }); const b = await launch(); const ctx = await b.newContext();
  const page = await openApp(lab, ctx, { cfg: { docs: lab.docs("site"), decide } });
  lab.reset(); const t0 = Date.now(); await page.evaluate(() => show("/_zaet/desk/files/index.html")); await reportUp(page);
  const f = reportFrame(page); const painted = (await f.evaluate(() => window.__painted)) - t0;
  const out = { painted, device: lab.S.device.filter((d) => d.path === "/index.html").length, all: lab.S.device.length, docHost: lab.S.docHits.length };
  await b.close(); await lab.close(); return out;
};
console.log(`point 2 | runs=${runs} | the device answers after ${delay} ms, so each extra request shows`);
for (const decide of ["worker", "shared", "twice"]) {
  const r = []; for (let i = 0; i < runs; i++) r.push(await timeFirstDoc(decide));
  const label = { worker: "kept; the worker sees the head and decides (head message, then keep message)", shared: "kept; the SharedWorker decides by content-type (one message)", twice: "asking twice: the worker sees the head, drops it, the document host asks again" }[decide];
  console.log(`${decide.padEnd(7)} | ${label}\n        | requests for /index.html at the device, each run: ${r.map((x) => x.device).join(",")} | all requests at the device: ${r.map((x) => x.all).join(",")} | first paint after show(), ms: ${r.map((x) => x.painted).join(",")} (median ${med(r.map((x) => x.painted))})`);
}

// ---- once: what the kept answer does when nobody comes for it, and what a reload does
{
  const lab = await startLab(); const b = await launch(); const ctx = await b.newContext();
  const page = await openApp(lab, ctx, { cfg: { docs: lab.docs("site"), decide: "worker" } });
  const st = () => page.evaluate(() => stats());
  console.log("--- a kept answer that is never fetched (the person is not signed in, so the wrapper stops before it asks), once, on a document that streams 200 x 64 KB");
  await page.evaluate(() => signin(null)); lab.reset();
  await page.evaluate(() => show("/_zaet/desk/files/slow.html")); await wait(1200);
  let s = await st(); console.log("1.2 s after the navigation:", JSON.stringify({ keptNow: s.keptNow, keptExpired: s.keptExpired, deviceEntry: lab.S.device.map((d) => `${d.path} ${d.done}`) }));
  await wait(5000); s = await st(); console.log("6.2 s after (the kept answer waits 5 s):", JSON.stringify({ keptNow: s.keptNow, keptExpired: s.keptExpired, deviceEntry: lab.S.device.map((d) => `${d.path} ${d.done}`) }));
  console.log("wrapper log:", JSON.stringify(lab.S.events.filter((e) => e.who === "wrapper")));
  await page.evaluate(() => signin("alice")); await page.evaluate(() => document.querySelectorAll("iframe").forEach((f) => f.remove()));

  console.log("--- a reload, once");
  lab.reset(); await page.evaluate(() => show("/_zaet/desk/files/index.html")); await reportUp(page);
  const c0 = lab.S.device.length; console.log("first document: requests at the device:", lab.S.device.map((d) => d.path).join(", "));
  const rf = reportFrame(page); await rf.evaluate(() => location.reload()); await until(async () => { try { return await reportFrame(page).evaluate(() => !!window.__painted && !!window.APP_RAN); } catch { return false; } }); await wait(300);
  console.log("reload of the report frame (at the document host): new requests at the device:", lab.S.device.slice(c0).map((d) => d.path).join(", "), "| the app's worker and the wrapper were not involved:", JSON.stringify(lab.S.events.filter((e) => e.who === "appsw").length) + " appsw events in total");
  const c1 = lab.S.device.length; const e1 = lab.S.events.length;
  const wf = page.frames().find((f) => f.url().includes("/_zaet/desk/files/index.html") && f.url().startsWith("http://a.localhost")); await wf.evaluate(() => location.reload());
  await wait(2500);
  console.log("reload of the wrapper (at the app): new requests at the device:", lab.S.device.slice(c1).map((d) => d.path).join(", "), "| events:", lab.S.events.slice(e1).filter((e) => ["appsw", "shared"].includes(e.who)).map((e) => e.ev).join(", "));
  await b.close(); await lab.close();
}

// ---- once each: other types are answered directly with the confined header; a trusted service runs at the app's origin
{
  const lab = await startLab(); const b = await launch(); const ctx = await b.newContext();
  const page = await openApp(lab, ctx, { cfg: { docs: lab.docs("site") } });
  for (const [what, p] of [["PDF", "file.pdf"], ["image", "pic.png"], ["plain text", "data.txt"]]) {
    lab.reset(); const tab = await ctx.newPage(); const seen = []; tab.on("response", (r) => { if (r.url().includes(p)) seen.push(`${r.status()} csp=${r.headers()["content-security-policy"] ?? "none"} fromSW=${r.fromServiceWorker()} type=${r.request().resourceType()}`); }); const resp = await tab.goto(`${lab.A}/_zaet/desk/files/${p}`); await wait(300);
    const h = resp.headers();
    console.log(`${what.padEnd(10)} | opened in a tab of its own | content-type: ${h["content-type"]} | content-security-policy: ${h["content-security-policy"]} | frames: ${tab.frames().length} | requests at the device: ${lab.S.device.length} | requests at the document host: ${lab.S.docHits.length} | wrapper events: ${lab.S.events.filter((e) => e.who === "wrapper").length} | every response seen for it: ${seen.join(" ; ")}`);
    await tab.close();
  }
  lab.reset(); await page.evaluate(() => show("/_zaet/desk/files/data.txt", "ft")); await wait(500);
  console.log("plain text in an iframe of the app's page | frame url:", page.frames().map((f) => f.url()).filter((u) => u.includes("data.txt")).join(","), "| appsw events:", JSON.stringify(lab.S.events.filter((e) => e.who === "appsw").map((e) => e.ev + ":" + (e.type || ""))));
  lab.reset(); await page.evaluate(() => show("/_zaet/desk/trusted/index.html", "tr")); await wait(1500);
  const tf = page.frames().find((f) => f.url().includes("/_zaet/desk/trusted/index.html") && f !== page.mainFrame());
  const r = await tf.evaluate(() => ({ origin: location.origin, sameOriginAsTheApp: (() => { try { return !!parent.document.title; } catch { return false; } })(), css: getComputedStyle(document.querySelector("h1")).color, js: !!window.APP_RAN, img: document.getElementById("img").naturalWidth }));
  console.log("trusted service desk/trusted, HTML in an iframe of the app's page:", JSON.stringify(r), "| requests at the document host:", lab.S.docHits.length, "| frames:", page.frames().length, "| appsw events:", JSON.stringify(lab.S.events.filter((e) => e.who === "appsw").map((e) => e.ev + ":" + e.trusted)));
  await b.close(); await lab.close();
}
