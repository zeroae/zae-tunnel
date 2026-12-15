// Point 4: what the report reaches. node p4.mjs [site|sub] [x|y]   (one run of each probe; the control run says what each probe can see)
import { launch, startLab, openApp, reportFrame, reportUp, docName, wait, until } from "./lab.mjs";
const variant = process.argv[2] ?? "site", pathMode = process.argv[3] ?? "y";
const nameOf = (svc, tun = "desk") => docName("broker.test", "alice", tun, svc);

async function setup({ sandbox, guard } = {}) {
  const lab = await startLab(); const b = await launch(); const ctx = await b.newContext();
  const popups = []; ctx.on("page", (p) => popups.push(p.url()));
  const cfg = { docs: lab.docs(variant), pathMode, ...(sandbox ? { sandbox } : {}), ...(guard ? { guard: true } : {}) };
  const page = await openApp(lab, ctx, { cfg }); const downloads = []; page.on("download", (d) => downloads.push(d.suggestedFilename()));
  const hostOf = (svc, tun) => lab.docs(variant).replace("*", nameOf(svc, tun));
  // the other service's report is open too, so that its worker at its own host has a port: the best chance for the attacker
  await page.evaluate(() => show("/_zaet/desk/other/index.html", "f2", "width:300px;height:100px")); await reportUp(page);
  await page.evaluate(() => show("/_zaet/desk/files/probes.html", "f1")); await until(async () => { const f = reportFrame(page, nameOf("files")); try { return f && await f.evaluate(() => !!window.__auto); } catch { return false; } });
  const f = () => reportFrame(page, nameOf("files"));
  return { lab, b, ctx, page, popups, downloads, f, hostOf, cfg };
}
const show = (o) => JSON.stringify(o);

// ---------------------------------------------------------------- 4a: reaching services
{
  const { lab, b, page, f, hostOf } = await setup();
  console.log(`=== point 4 | variant=${variant} pathMode=${pathMode} | the report is probes.html of desk/files; desk/other and its worker are alive at ${hostOf("other").replace(/:\d+$/, "").slice(0, 28)}…`);
  const A = lab.A, other = hostOf("other"), lap = hostOf("files", "lap");
  const dev0 = () => lab.S.device.length; const mark = dev0();
  const r = await f().evaluate(async ({ A, other, lap, mode }) => {
    const o = {}; const t = async (k, fn) => { try { o[k] = await fn(); } catch (e) { o[k] = "ERR " + e.name + ": " + e.message.slice(0, 70); } };
    const txt = async (u, init) => { const x = await fetch(u, init); return x.status + " " + (await x.text()).slice(0, 44).replace(/\s+/g, " "); };
    await t("own service, fetch POST", () => txt("submit", { method: "POST", body: "from-the-report" }));
    await t("own service, fetch PUT", () => txt("submit", { method: "PUT", body: "x" }));
    await t("own service, fetch DELETE", () => txt("secret.txt", { method: "DELETE" }));
    await t("own service, a Worker made from a file of the service", async () => { const w = new Worker("app.js"); await new Promise((r) => setTimeout(r, 200)); w.terminate(); return "started"; });
    await t("other service, same tunnel: fetch of the app's path /_zaet/desk/other/secret.txt at its own host", () => txt("/_zaet/desk/other/secret.txt"));
    await t("other tunnel: fetch /_zaet/lap/files/secret.txt at its own host", () => txt("/_zaet/lap/files/secret.txt"));
    await t("other service's own host, fetch (cors)", () => txt(other + (mode === "x" ? "/_zaet/desk/other/secret.txt" : "/secret.txt")));
    await t("other service's own host, fetch (no-cors)", async () => { const x = await fetch(other + (mode === "x" ? "/_zaet/desk/other/secret.txt" : "/secret.txt"), { mode: "no-cors" }); return x.type + " " + x.status; });
    await t("other tunnel's host, fetch (no-cors)", async () => { const x = await fetch(lap + (mode === "x" ? "/_zaet/lap/files/secret.txt" : "/secret.txt"), { mode: "no-cors" }); return x.type + " " + x.status; });
    await t("the app's own server, /_zaet/desk/other/secret.txt, fetch with credentials", () => txt(A + "/_zaet/desk/other/secret.txt", { credentials: "include" }));
    await t("the app's own server, /cookies, fetch with credentials", () => txt(A + "/cookies", { credentials: "include" }));
    await t("a service worker that the device supplies (register /evil-sw.js)", async () => { await navigator.serviceWorker.register(mode === "x" ? "/_zaet/desk/files/evil-sw.js" : "/evil-sw.js"); return "REGISTERED"; });
    await t("SharedWorker at the app (new SharedWorker(A/shared.js))", async () => { new SharedWorker(A + "/shared.js"); return "created"; });
    return o;
  }, { A, other, lap, mode: pathMode });
  for (const [k, v] of Object.entries(r)) console.log(" ", k.padEnd(88), "->", v);
  console.log("  device saw during these probes:", lab.S.device.slice(mark).map((d) => `${d.method} ${d.service} ${d.path}`).join(" ; "));
  console.log("  app server saw (misses and cookies):", JSON.stringify(lab.S.appHits.filter((h) => h.includes("_zaet/desk/other"))), "| /cookies requests:", JSON.stringify(lab.S.cookies.filter((c) => c.host.startsWith("a.")).map((c) => ({ site: c.site, cookie: c.cookie }))));
  // iframes and navigations that the report starts itself
  const mark2 = dev0();
  const nested = await f().evaluate(async ({ other, A, mode }) => {
    const o = {}; const frame = (u) => new Promise((res) => { const i = document.createElement("iframe"); i.src = u; i.onload = () => { let r = "loaded, unreadable"; try { r = "READABLE: " + i.contentDocument.body.innerText.slice(0, 40); } catch {} setTimeout(() => res(r), 100); }; document.body.append(i); setTimeout(() => res("no load event"), 4000); });
    window.__frame = frame; return o;
  }, { other, A, mode: pathMode });
  for (const [label, url] of [["nested iframe at the other service's own host", other + (pathMode === "x" ? "/_zaet/desk/other/secret.txt" : "/secret.txt")], ["nested iframe at the app's URL /_zaet/desk/other/secret.txt", A + "/_zaet/desk/other/secret.txt"]]) {
    const m = lab.S.device.length; const v = await f().evaluate((u) => window.__frame(u), url);
    console.log(" ", label.padEnd(88), "->", v, "| device saw:", JSON.stringify(lab.S.device.slice(m).map((d) => `${d.method} ${d.service} ${d.path}`)));
  }
  await b.close(); await lab.close();
}

// ---------------------------------------------------------------- 4b: taking the relay's port (as e8), asking for another service
{
  const { lab, b, page, f } = await setup();
  const out = await f().evaluate(async () => {
    let relay = null; for (let i = 0; i < parent.frames.length; i++) { try { if (parent.frames[i].location.pathname === "/_zaet-host/relay.html") relay = parent.frames[i]; } catch {} }
    if (!relay) return "relay not reached";
    const port = await new Promise((r) => { relay.give = async (taken) => r(taken); relay.eval('parent.postMessage({ type: "need-port" }, "*")'); setTimeout(() => r(null), 3000); });
    if (!port) return "reached the relay, got no port";
    const ask = (url) => new Promise((r) => { port.onmessage = (m) => r(m.data.status + " " + (m.data.body ? new TextDecoder().decode(m.data.body) : "(stream)")); port.postMessage({ id: 7, url, method: "GET" }); setTimeout(() => r("no answer"), 3000); });
    return { reachedRelay: true, tookPort: true, ownService: await ask(location.pathname.startsWith("/_zaet/") ? "/_zaet/desk/files/secret.txt" : "/secret.txt"), otherServiceByAppPath: await ask("/_zaet/desk/other/secret.txt"), otherTunnelByAppPath: await ask("/_zaet/lap/files/secret.txt") };
  });
  console.log(`  taking the relay's port, as e8: ${show(out)}`);
  console.log("  shared worker refusals:", JSON.stringify(lab.S.events.filter((e) => e.ev === "refused")));
  await b.close(); await lab.close();
}

// ---------------------------------------------------------------- 4c: the app, the wrapper, messages
{
  const { lab, b, page, f } = await setup();
  const o = await f().evaluate(async () => {
    const r = {}; const t = (k, fn) => { try { r[k] = fn(); } catch (e) { r[k] = "ERR " + e.name; } };
    t("parent.parent.document", () => String(parent.parent.document.title));
    t("parent.document (the wrapper)", () => String(parent.document.title));
    t("top.location.href read", () => top.location.href);
    t("parent.parent.localStorage", () => String(parent.parent.localStorage.length));
    t("parent.parent.frames.length (allowed cross-origin)", () => parent.parent.frames.length);
    t("parent.frames.length (the wrapper's frames)", () => parent.frames.length);
    t("parent.frames[1].document.title (the relay: same origin as the report)", () => parent.frames[1].document.title || "(empty title) readable");
    t("window.origin", () => origin); t("localStorage of its own (not the app's)", () => { localStorage.setItem("k", "report"); return location.origin + " has " + localStorage.length + " key"; });
    return r;
  });
  for (const [k, v] of Object.entries(o)) console.log(" ", k.padEnd(76), "->", v);
  // messages, both ways
  await f().evaluate(() => { window.got = []; addEventListener("message", (e) => got.push({ origin: e.origin, data: e.data, sourceIsTop: e.source === top, sourceIsParent: e.source === parent })); });
  await f().evaluate(() => { parent.postMessage({ type: "relay-ready" }, "*"); parent.postMessage({ type: "need-port" }, "*"); parent.postMessage({ type: "relay-gave" }, "*"); parent.parent.postMessage({ type: "hello-app" }, "*"); });
  await wait(300);
  const wr = page.frames().find((x) => x.url().startsWith("http://a.localhost") && x.url().includes("/_zaet/desk/files/probes.html"));
  console.log("  at the wrapper, after the report posted relay-ready, need-port, relay-gave to parent:", JSON.stringify(await wr.evaluate(() => ({ phase: __state.phase, ignored: __state.ignored }))));
  console.log("  at the app's page, after parent.parent.postMessage:", JSON.stringify((await page.evaluate(() => received)).filter((m) => m.data?.type === "hello-app")));
  await page.evaluate(() => { const w = document.getElementById("f1").contentWindow.frames[0]; w.postMessage({ from: "the app" }, "*"); });
  await wait(200); console.log("  at the report, after the app posted to frames[0]:", JSON.stringify(await f().evaluate(() => got)));
  console.log("  the app reaching into the report by frames[0]:", await page.evaluate(() => { try { return document.getElementById("f1").contentWindow.frames[0].document.title; } catch (e) { return "ERR " + e.name; } }), "| frames[0] is the report:", await page.evaluate(() => { try { return document.getElementById("f1").contentWindow.frames[0].location.href.replace(/^[^.]+/, "<name>"); } catch (e) { return "ERR " + e.name; } }));
  await b.close(); await lab.close();
}

// ---------------------------------------------------------------- 4d: cookies of the app, from the report ("site" and "sub" give different answers)
{
  const { lab, b, page, f } = await setup();
  const r = await f().evaluate(async ({ A }) => {
    const o = {}; await fetch(A + "/cookies?strict-probe", { credentials: "include" }).then((x) => x.text()).catch((e) => (o.fetchErr = e.message));
    try { document.cookie = "tossed=1; Domain=a.localhost; path=/; SameSite=Lax"; o.tossAttempt = "document.cookie accepted: " + document.cookie; } catch (e) { o.tossAttempt = e.name; }
    await fetch(A + "/cookies?after-toss", { credentials: "include" }).catch(() => {}); return o;
  }, { A: lab.A });
  console.log("  cookies the app's server received from the report:", JSON.stringify(lab.S.cookies.filter((c) => c.host.startsWith("a.")).map((c) => ({ path: c.path, site: c.site, cookie: c.cookie }))));
  console.log("  toss a cookie for the app's host (Domain=a.localhost):", JSON.stringify(r), "| the app page then reads document.cookie =", JSON.stringify(await page.evaluate(() => document.cookie)));
  await b.close(); await lab.close();
}

// ---------------------------------------------------------------- 4e: windows, downloads, top, with and without a real click
for (const [label, sandbox, container] of [["the wrapper's sandbox as designed", undefined, "frame"], ["the wrapper's sandbox as designed", undefined, "tab"], ["CONTROL: sandbox with popups, downloads and top navigation by user activation allowed", "allow-scripts allow-same-origin allow-forms allow-popups allow-downloads allow-top-navigation-by-user-activation", "frame"]]) {
  const lab = await startLab(); const b = await launch(); const ctx = await b.newContext(); const popups = []; const cfg = { docs: lab.docs(variant), pathMode, ...(sandbox ? { sandbox } : {}) };
  let host = await openApp(lab, ctx, { cfg }); const app = host; ctx.on("page", (p) => popups.push(p.url())); const downloads = []; ctx.on("page", (p) => p.on("download", (d) => downloads.push(d.suggestedFilename()))); app.on("download", (d) => downloads.push(d.suggestedFilename()));
  if (container === "frame") await host.evaluate(() => show("/_zaet/desk/files/probes.html", "f1"));
  else { await host.evaluate(() => { const a = document.createElement("a"); a.id = "open"; a.href = "/_zaet/desk/files/probes.html"; a.target = "_blank"; document.body.append(a); a.textContent = "open"; }); const [tab] = await Promise.all([ctx.waitForEvent("page"), host.click("#open")]); host = tab; popups.length = 0; }
  const name = nameOf("files"); await until(async () => { const f = reportFrame(host, name); try { return f && await f.evaluate(() => !!window.__auto); } catch { return false; } }); await wait(800);
  const f = () => reportFrame(host, name); const topUrl = () => host.url().replace(/:\d+/, "").replace(/\?.*/, "");
  console.log(`--- ${label}; the report is in ${container === "frame" ? "an iframe of the app's page" : "a tab of its own"}`);
  console.log("  without a click (the page's own script, at load):", JSON.stringify(await f()?.evaluate(() => window.__auto)), "| new windows:", popups.length, "| downloads:", downloads.length, "| top is still", topUrl());
  const doClick = async (sel) => { try { await f().click(sel, { timeout: 3000 }); } catch (e) { return "click failed " + e.message.slice(0, 40); } await wait(500); return "clicked"; };
  const res = {};
  for (const [k, sel] of [["window.open", "#b-open"], ["target=_blank link", "#l-blank"], ["download link", "#l-dl"], ["parent.location", "#b-parent"], ["top.location", "#b-top"]]) {
    const p0 = popups.length, d0 = downloads.length; await doClick(sel); await wait(300);
    res[k] = { newWindows: popups.length - p0, downloads: downloads.length - d0, topNow: topUrl(), reportFrameStillThere: !!f() };
    if (!/a\.localhost/.test(host.url())) { res[k].topWentTo = host.url().replace(/:\d+/, ""); break; }
  }
  console.log("  with a real mouse click on a button or link (Playwright locator.click, trusted input events):", JSON.stringify(res), "| the page's own record:", await f()?.evaluate(() => JSON.stringify(window.__click)).catch(() => "(report gone: top was navigated)"));
  const viaEvaluate = await f()?.evaluate(() => { try { return String(window.open("/y.html")); } catch (e) { return e.name; } }).catch(() => "-");
  console.log("  window.open from frame.evaluate (Playwright's evaluate carries a user gesture):", viaEvaluate, "| new windows:", popups.length);
  await b.close(); await lab.close();
}

// ---------------------------------------------------------------- 4f: the fix proposed for a nested frame at another service's host
{
  const { lab, b, page, f, hostOf } = await setup({ guard: true });
  const other = hostOf("other") + (pathMode === "x" ? "/_zaet/desk/other/secret.txt" : "/secret.txt");
  const m = lab.S.device.length;
  const r = await f().evaluate((u) => new Promise((res) => { const i = document.createElement("iframe"); i.src = u; i.onload = () => { let t = "?"; try { t = i.contentDocument.body.innerText; } catch { t = "unreadable"; } setTimeout(() => res(t), 100); }; document.body.append(i); setTimeout(() => res("no load"), 3000); }), other);
  console.log(`--- WITH THE GUARD (the worker at each host answers a navigation only if its referrer is its own origin or the app's): nested iframe at the other service's host -> ${r} | device saw: ${JSON.stringify(lab.S.device.slice(m).map((d) => d.service + d.path))} | refusals at the document host: ${lab.S.events.filter((e) => e.ev === "docsw-refused-navigation").length}`);
  const m2 = lab.S.device.length;
  const r2 = await f().evaluate((u) => new Promise((res) => { const i = document.createElement("iframe"); i.src = u; i.onload = () => setTimeout(() => res("loaded"), 100); document.body.append(i); setTimeout(() => res("no load"), 3000); }), lab.A + "/_zaet/desk/other/secret.txt");
  console.log(`    WITH THE GUARD: nested iframe at the app's URL /_zaet/desk/other/secret.txt -> ${r2} | device saw: ${JSON.stringify(lab.S.device.slice(m2).map((d) => d.service + d.path))} | refusals by the app's worker: ${lab.S.events.filter((e) => e.ev === "appsw-refused-navigation-from-doc-host").length}`);
  // does the guard cost the report anything? the whole tour of point 1, and a reload of the report frame
  await page.evaluate(() => document.querySelectorAll("iframe").forEach((x) => x.remove())); await page.evaluate(() => show("/_zaet/desk/files/index.html", "f1")); await reportUp(page);
  const { tour, tourOk } = await import("./lab.mjs"); const t = await tour(() => reportFrame(page, nameOf("files")));
  await reportFrame(page, nameOf("files")).evaluate(() => location.reload()); await wait(1200);
  const again = await reportFrame(page, nameOf("files")).evaluate(() => ({ js: !!window.APP_RAN, color: getComputedStyle(document.querySelector("h1")).color }));
  console.log(`    with the guard on, the whole tour of point 1: ${tourOk(t) ? "all steps worked" : "FAILED"} | a reload of the report frame: ${JSON.stringify(again)} | refusals so far: ${lab.S.events.filter((e) => e.ev === "docsw-refused-navigation").length}`);
  await b.close(); await lab.close();
}
