// Point 5, second look: the attacks on another service against defences that refuse no link of a document's own.
//   check     : the host's name is H(origin of the app, H(broker, person, tunnel, service)); the relay is given the inner hash and
//               checks its own name against the origin of whoever talks to it (as VS Code's webviews do). No setting in the files.
//               And decision 3 of ADR-0004-004 (no form from another origin) at the app's worker and at the document host's.
//   ancestors : the author's server sends `Content-Security-Policy: frame-ancestors <app>` with relay.html.
// node p5c.mjs <runs> [site|sub]
import { launch, startLab, openApp, reportFrame, docName, wait, until, tour, tourOk } from "./lab.mjs";
const runs = +process.argv[2] || 1, variant = process.argv[3] ?? "site";
const painted = (page, name) => until(async () => { const f = reportFrame(page, name); try { return f && (await f.evaluate(() => !!window.__painted)); } catch { return false; } });
const tally = {}; const count = (k, v) => { (tally[k] ??= {})[v] = (tally[k][v] || 0) + 1; };
for (const [label, cfg] of [["none", {}], ["check", { check: true }], ["ancestors", { ancestors: true }], ["check+ancestors", { check: true, ancestors: true }]]) {
  for (let i = 0; i < runs; i++) for (const attack of ["a", "b", "c", "d", "e", "own"]) {
    const lab = await startLab(); const b = await launch(); const ctx = await b.newContext();
    const nameOf = (svc) => docName("broker.test", "alice", "desk", svc, cfg.check ? lab.A : undefined);
    const open = () => openApp(lab, ctx, { cfg: { docs: lab.docs(variant), ...cfg } });
    const page = await open().catch((e) => { count("(the first load of the app was reset and tried again)", e.message.slice(0, 40)); return open(); });
    await page.evaluate(() => show("/_zaet/desk/other/index.html", "f2", "width:300px;height:100px"));
    const up2 = await painted(page, nameOf("other")); await reportFrame(page, nameOf("other"))?.evaluate(() => localStorage.setItem("secret", "DATA-OF-SERVICE-OTHER"));
    await page.evaluate(() => show("/_zaet/desk/files/index.html", "f1")); const up1 = await painted(page, nameOf("files"));
    if (!up1 || !up2) { count(`${label} | ${attack}`, "NOT SHOWN AT THE HOST"); await b.close(); await lab.close(); continue; }
    const f = reportFrame(page, nameOf("files")); const other = lab.docs(variant).replace("*", nameOf("other")); const m = lab.S.device.length;
    const seen = () => lab.S.device.slice(m).map((d) => d.method + " " + d.service + d.path).filter((x) => x.includes("other"));
    const post = (u) => f.evaluate((u) => { const x = document.createElement("form"); x.method = "post"; x.action = u; const i = document.createElement("input"); i.name = "evil"; i.value = "1"; x.append(i); document.body.append(x); x.submit(); }, u);
    let r;
    if (attack === "a") { await f.evaluate((u) => { location.href = u; }, other + "/secret.txt"); await wait(1200); r = "device: " + JSON.stringify(seen()); }
    if (attack === "b") { await f.evaluate((u) => { location.href = u; }, lab.A + "/_zaet/desk/other/index.html"); await wait(2000); r = "device: " + JSON.stringify(seen().filter((x) => x.includes("index"))); }
    if (attack === "c") { await post(lab.A + "/_zaet/desk/other/submit"); await wait(1500); r = "device: " + JSON.stringify(seen().filter((x) => x.startsWith("POST"))); }
    if (attack === "e") { await post(other + "/submit"); await wait(1500); r = "device: " + JSON.stringify(seen().filter((x) => x.startsWith("POST"))); }
    if (attack === "d") r = await f.evaluate(async (other) => {
      const relay = await new Promise((res) => { const i = document.createElement("iframe"); i.src = other + "/_zaet-host/relay.html"; i.onload = () => res(i); document.body.append(i); });
      const mc = new MessageChannel(); let asked = 0;
      mc.port1.onmessage = (m) => { asked++; mc.port1.postMessage({ id: m.data.id, status: 200, headers: { "content-type": "text/html" }, body: new TextEncoder().encode('<script>parent.postMessage({ stolen: localStorage.getItem("secret") }, "*")<\/script>').buffer }); };
      const got = new Promise((res) => { addEventListener("message", (e) => { if (e.data?.stolen !== undefined) res(e.data.stolen); }); setTimeout(() => res("nothing"), 3000); });
      await new Promise((r) => setTimeout(r, 1000)); relay.contentWindow.postMessage({ type: "port", inner: "guess" }, "*", [mc.port2]); await new Promise((r) => setTimeout(r, 500));
      const n = document.createElement("iframe"); n.src = other + "/evil.html"; document.body.append(n);
      return `read: ${await got}, our port asked: ${asked}`; }, other);
    if (attack === "own") { const t = await tour(() => reportFrame(page, nameOf("files"))).catch((e) => ({ err: e.message.slice(0, 80) })); let ok = false; try { ok = tourOk(t); } catch {}
      await page.evaluate(() => show("/_zaet/desk/files/noref.html", "f1")); await wait(1200); await reportFrame(page, nameOf("files"))?.click("#sub", { timeout: 3000 }).catch(() => {}); await wait(800);
      const p = await reportFrame(page, nameOf("files"))?.evaluate(() => location.pathname + " " + (document.body.innerText.startsWith("refused") ? "REFUSED" : "shown")).catch(() => "?");
      r = `tour ok: ${ok}; link in a document with no referrer: ${p}`; }
    count(`${label} | ${attack}`, r); await b.close(); await lab.close();
  }
}
console.log(`p5c | ${variant} | ${runs} runs each`);
for (const [k, v] of Object.entries(tally)) console.log(k.padEnd(24), JSON.stringify(v));
