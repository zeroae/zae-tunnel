// Point 3: paths at the document host. X = the same path as at the app (/_zaet/desk/files/...), Y = the service at the root of its host.
// node p3.mjs   (once for each way)
import { launch, startLab, openApp, reportFrame, reportUp, tour, tourOk, wait, until } from "./lab.mjs";
for (const mode of ["x", "y"]) {
  const lab = await startLab(); const b = await launch(); const ctx = await b.newContext();
  const page = await openApp(lab, ctx, { cfg: { docs: lab.docs("site"), pathMode: mode } });
  console.log(`=== way ${mode.toUpperCase()}: ${mode === "x" ? "the same path as at the app" : "the service at the root of its own host"}`);
  // the ordinary report, by relative URLs
  await page.evaluate(() => show("/_zaet/desk/files/index.html")); await reportUp(page);
  const t = await tour(() => reportFrame(page)); const f0 = reportFrame(page);
  console.log("relative URLs, the whole tour of point 1:", tourOk(t) ? "all steps worked" : "FAILED " + JSON.stringify(t).slice(0, 200), "| location.pathname of the report:", t.index.path, "(the app's URL was /_zaet/desk/files/index.html)");
  // root-relative
  lab.S.docHits.length = 0; lab.S.device.length = 0;
  await page.evaluate(() => document.querySelectorAll("iframe").forEach((f) => f.remove()));
  await page.evaluate(() => show("/_zaet/desk/files/root.html")); await until(async () => { const f = reportFrame(page); try { return f && (await f.evaluate(() => document.readyState === "complete")); } catch { return false; } }); await wait(500);
  const f = () => reportFrame(page);
  const r = await f().evaluate(() => ({ path: location.pathname, assetScriptRan: window.APP_RAN === true, assetPath: window.ASSET_PATH ?? null, styled: getComputedStyle(document.querySelector("h1")).color, image: document.getElementById("img").naturalWidth }));
  console.log("root.html (script /assets/app.js, style /style.css, image /pic.png, all root-relative):", JSON.stringify(r));
  console.log("   requests that went to the document host's own server for it:", JSON.stringify(lab.S.docHits.map((d) => d.path)), "| device saw:", lab.S.device.map((d) => d.path).join(", "));
  const click = async (sel, frag) => { await f().click(sel, { timeout: 3000 }).catch(() => {}); await wait(900); try { return await f().evaluate(() => ({ path: location.pathname + location.search, title: document.title, text: document.body.innerText.slice(0, 40).replace(/\n/g, " ") })); } catch (e) { return "ERR " + e.message.slice(0, 60); } };
  console.log("   click a root-relative link /index.html     ->", JSON.stringify(await click("#toindex")));
  await page.evaluate(() => document.querySelectorAll("iframe").forEach((x) => x.remove())); await page.evaluate(() => show("/_zaet/desk/files/root.html")); await wait(1500);
  console.log("   click a root-relative GET form /search?q=  ->", JSON.stringify(await click("#bget")));
  await page.evaluate(() => document.querySelectorAll("iframe").forEach((x) => x.remove())); await page.evaluate(() => show("/_zaet/desk/files/root.html")); await wait(1500);
  console.log("   click a link whose answer is 302 Location: /sub/page.html (root-relative redirect) ->", JSON.stringify(await click("#redir")));
  await page.evaluate(() => document.querySelectorAll("iframe").forEach((x) => x.remove())); await page.evaluate(() => show("/_zaet/desk/files/root.html")); await wait(1500);
  console.log("   click a link whose answer is 302 Location: sub/page.html (relative redirect)       ->", JSON.stringify(await click("#redirrel")));
  await page.evaluate(() => document.querySelectorAll("iframe").forEach((x) => x.remove())); await page.evaluate(() => show("/_zaet/desk/files/index.html")); await reportUp(page);
  await f().evaluate(() => { location.href = "redir"; }); await wait(1200);
  console.log("   from index.html, a relative URL 'redir' whose answer is 302 Location: /sub/page.html (root-relative redirect, reached by a URL that works) ->", JSON.stringify(await f().evaluate(() => ({ path: location.pathname, title: document.title, styled: getComputedStyle(document.querySelector("h1")).color }))));
  // what each way gives away or reserves
  const d = await f().evaluate(async () => { const o = {}; for (const u of ["/_zaet-host/relay.html", "/_zaet/desk/other/secret.txt", "/secret.txt", "/_zaet/desk/files/secret.txt"]) { try { const x = await fetch(u); o[u] = x.status + " " + (await x.text()).slice(0, 36).replace(/\s+/g, " "); } catch (e) { o[u] = "ERR " + e.message; } } return o; });
  console.log("   fetch from the report: ", JSON.stringify(d));
  await b.close(); await lab.close();
}
