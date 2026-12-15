// Point 6, extra, once each: in a document that is shown confined after a failure, the person clicks a link to the next HTML file.
import { launch, startLab, openApp, wait, until } from "./lab.mjs";
for (const remember of [false, true]) {
  const lab = await startLab(); const b = await launch(); const ctx = await b.newContext();
  const page = await openApp(lab, ctx, { cfg: { docs: lab.docs("site"), remember } }); await lab.setDocMode("refuse");
  await page.evaluate(() => show("/_zaet/desk/files/index.html", "f1")); await wait(1500);
  const conf = () => page.frames().find((f) => f !== page.mainFrame() && f.url().includes("/_zaet/desk/files/"));
  console.log(`--- document host refusing, remembered=${remember}: the first document is shown confined at ${conf().url().replace(/^http:\/\/[^/]+/, "")}`);
  await conf().click("#sub", { timeout: 3000 }).catch((e) => console.log("click:", e.message.slice(0, 80))); await wait(2500);
  const f = conf(); const r = await f.evaluate(() => ({ url: location.pathname, origin: String(origin), text: document.body.innerText.slice(0, 90).replace(/\n+/g, " | "), css: document.querySelector("h1") && getComputedStyle(document.querySelector("h1")).color })).catch((e) => e.message.slice(0, 60));
  console.log("    after the click:", JSON.stringify(r), "| wrapper attempts at the document host:", lab.S.events.filter((e) => e.ev === "relay").length, "| appsw:", lab.S.events.filter((e) => e.who === "appsw").map((e) => e.ev).join(","));
  await b.close(); await lab.close();
}
