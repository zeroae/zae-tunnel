// Point 5, extra, once: what the guard costs a document that sends no referrer (<meta name=referrer content=no-referrer>).
import { launch, startLab, openApp, reportFrame, docName, wait, until } from "./lab.mjs";
for (const guard of [false, true]) {
  const lab = await startLab(); const b = await launch(); const ctx = await b.newContext();
  const page = await openApp(lab, ctx, { cfg: { docs: lab.docs("site"), guard } });
  await page.evaluate(() => show("/_zaet/desk/files/noref.html")); const name = docName("broker.test", "alice", "desk", "files");
  await until(async () => { const f = reportFrame(page, name); try { return f && await f.evaluate(() => !!window.__painted); } catch { return false; } });
  const f = () => reportFrame(page, name);
  console.log(`guard ${guard ? "ON " : "off"}: first load of the no-referrer document: ${f() ? "shown at the host" : "not shown"}`);
  await f().click("#sub", { timeout: 3000 }).catch(() => {}); await wait(1200);
  console.log(`          after a click on its link: ${JSON.stringify(await f().evaluate(() => ({ path: location.pathname, text: document.body.innerText.slice(0, 70).replace(/\n+/g, " | ") })))}`);
  await b.close(); await lab.close();
}
