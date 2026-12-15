// Point 1: the app's worker answers a navigation to /_zaet/desk/files/index.html with the wrapper, in an iframe of the app's page
// (a frame in a frame) and in a tab opened by a plain link. node p1.mjs [runs=10] [site|sub] [x|y]
import { launch, startLab, openApp, reportFrame, reportUp, tour, tourOk, wait, until, cfgFor, appUrl } from "./lab.mjs";
const runs = +(process.argv[2] ?? 10), variant = process.argv[3] ?? "site", pathMode = process.argv[4] ?? "y";
const tally = { frame: 0, tab: 0, framePaint: 0 }; const rows = [];
const one = async (kind, run) => {
  const lab = await startLab(); const b = await launch(); const ctx = await b.newContext();
  const cfg = { docs: lab.docs(variant), pathMode };
  const page = await openApp(lab, ctx, { cfg });
  let host;
  if (kind === "frame") { await page.evaluate(() => show("/_zaet/desk/files/index.html")); host = page; }
  else { await page.evaluate(() => { const a = document.createElement("a"); a.id = "open"; a.href = "/_zaet/desk/files/index.html"; a.target = "_blank"; a.textContent = "open"; document.body.append(a); });
    const [tab] = await Promise.all([ctx.waitForEvent("page"), page.click("#open")]); host = tab; }
  await reportUp(host);
  const frames = host.frames().map((f) => { try { return new URL(f.url()).host.replace(/^[a-z2-7]{52}/, "<name>") + new URL(f.url()).pathname; } catch { return "(blank)"; } });
  const first = lab.S.device.map((d) => d.method + " " + d.path); const firstDocHits = lab.S.docHits.length;
  const t = await tour(() => reportFrame(host)); const ok = tourOk(t);
  const st = await host.evaluate(() => window.__state ?? null).catch(() => null) ?? await host.frames().find((f) => f.url().includes("/_zaet/desk/files/index.html"))?.evaluate(() => window.__state);
  const dev = first.filter((d) => d === "GET /index.html").length;
  rows.push({ kind, run, ok, frames: frames.length, indexHtmlRequestsAtDeviceForTheFirstDocument: dev, deviceSawForFirstDocument: first.length, docHostServerHitsForFirstDocument: firstDocHits, wrapperPhase: st?.phase });
  if (run === 1) { console.log(`--- ${kind}, run 1 in full`); console.log(JSON.stringify(t)); console.log("frames:", frames.join(" | ")); console.log("device saw for the first document:", first.join(", ")); console.log("doc host server saw:", lab.S.docHits.map((d) => d.path.replace(/\?.*/, "")).join(", ")); }
  if (ok) tally[kind]++;
  await b.close(); await lab.close();
};
console.log(`point 1 | variant=${variant} pathMode=${pathMode} runs=${runs}`);
for (let i = 1; i <= runs; i++) { await one("frame", i); await one("tab", i); }
console.log("rows:"); for (const r of rows) console.log(JSON.stringify(r));
console.log(`RESULT frame in a frame: ${tally.frame}/${runs} runs completed the whole tour; tab by a plain link: ${tally.tab}/${runs}`);

// ---- extras, once: a deeper path, a query and a fragment, an SVG document, the folder itself, a missing slash
{
  const lab = await startLab(); const b = await launch(); const ctx = await b.newContext();
  const page = await openApp(lab, ctx, { cfg: { docs: lab.docs(variant), pathMode } });
  const probe = async (label, url, check) => {
    await page.evaluate(() => document.querySelectorAll("iframe").forEach((f) => f.remove()));
    await page.evaluate((u) => show(u), url); await until(async () => { const f = reportFrame(page); try { return f && (await f.evaluate(() => document.readyState === "complete")) && f.url().includes(check.frag); } catch { return false; } });
    await wait(300); const f = reportFrame(page);
    const r = f ? await f.evaluate(() => ({ path: location.pathname, search: location.search, hash: location.hash, title: document.title, color: document.querySelector("h1") && getComputedStyle(document.querySelector("h1")).color, js: !!window.APP_RAN, svg: window.SVG_RAN === true, type: document.contentType })) : "no report frame";
    console.log(`extra | ${label} | ${url} ->`, JSON.stringify(r));
  };
  await probe("deeper path, a query and a fragment", "/_zaet/desk/files/deep/a/b/c/report.html?x=1&y=two#frag", { frag: "report.html" });
  await probe("an SVG document", "/_zaet/desk/files/doc.svg", { frag: "doc.svg" });
  await probe("the folder itself", "/_zaet/desk/files/", { frag: "/" });
  const r308 = await page.evaluate(async () => { const r = await fetch("/_zaet/desk/files", { redirect: "manual" }); return [r.type, r.status]; });
  console.log("extra | /_zaet/desk/files without the slash, fetch redirect:manual ->", JSON.stringify(r308));
  await b.close(); await lab.close();
}
