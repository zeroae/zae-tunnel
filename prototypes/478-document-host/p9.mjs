// Point 9: costs. Time until the first report has painted, cold and warm, against the same file confined; frames and requests for each document.
// node p9.mjs [runs=10] [site|sub]
import { launch, startLab, openApp, reportFrame, wait, until } from "./lab.mjs";
const runs = +(process.argv[2] ?? 10), variant = process.argv[3] ?? "site";
const med = (a) => a.slice().sort((x, y) => x - y)[Math.floor(a.length / 2)]; const show = (a) => `${a.join(",")} (median ${med(a)}, min ${Math.min(...a)}, max ${Math.max(...a)})`;
const rows = { "confined, cold": [], "confined, warm": [], "document host, cold": [], "document host, warm": [] }; const counts = {};
async function measure(lab, page, service, label, atHost) {
  await page.evaluate(() => document.querySelectorAll("iframe").forEach((f) => f.remove())); await wait(150);
  const d0 = lab.S.device.length, a0 = lab.S.appHits.length, h0 = lab.S.docHits.length, e0 = lab.S.events.length;
  const t0 = Date.now(); await page.evaluate((s) => show(`/_zaet/${s}/index.html`), service);
  const painted = await until(async () => { for (const f of page.frames()) { if (f === page.mainFrame()) continue; try { const v = await f.evaluate(() => window.__painted); if (v) return v; } catch {} } return null; }, 15000, 5);
  const ms = painted - t0; await wait(300);
  const frames = page.frames().filter((f) => f !== page.mainFrame()).length;
  counts[label] = { frames, deviceRequests: lab.S.device.length - d0, deviceIndex: lab.S.device.slice(d0).filter((d) => d.path === "/index.html").length, appServerRequests: lab.S.appHits.length - a0, docHostServerRequests: lab.S.docHits.slice(h0).map((h) => h.path.replace(/\?.*/, "")), wrapper: lab.S.events.slice(e0).filter((e) => e.who === "wrapper").map((e) => e.ev + (e.ms ? "@" + e.ms : "")).join(" ") };
  rows[label].push(ms);
}
console.log(`point 9 | variant=${variant} runs=${runs} | "painted" = two animation frames after the load event of the report's own document, measured by its own inline script (Date.now), from the call that adds the iframe`);
for (let i = 0; i < runs; i++) {
  const lab = await startLab(); const b = await launch();
  const c1 = await b.newContext(); const p1 = await openApp(lab, c1, { cfg: { docs: lab.docs(variant), noDocs: ["desk/confined"] } });
  await measure(lab, p1, "desk/confined", "confined, cold"); await measure(lab, p1, "desk/confined", "confined, warm");
  const c2 = await b.newContext(); const p2 = await openApp(lab, c2, { cfg: { docs: lab.docs(variant), noDocs: ["desk/confined"] } });
  await measure(lab, p2, "desk/files", "document host, cold", true); await measure(lab, p2, "desk/files", "document host, warm", true);
  if (i === 0) for (const [k, v] of Object.entries(counts)) console.log(`   run 1, ${k.padEnd(20)}: frames under the app's page: ${v.frames} | requests at the device: ${v.deviceRequests} (index.html ${v.deviceIndex}) | requests to the app's server: ${v.appServerRequests} | requests to the document host's server: ${JSON.stringify(v.docHostServerRequests)} | wrapper log: ${v.wrapper}`);
  await b.close(); await lab.close();
}
for (const [k, v] of Object.entries(rows)) console.log(`${k.padEnd(20)} ms: ${show(v)}`);
console.log("(the confined document has no style, no script of the report and no image: its parts do not load. The report at the document host loads index.html, style.css, app.js and pic.png.)");
