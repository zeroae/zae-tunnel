// E5: what a document at D can reach of the app, from inside a frame of the app's page. The frame is a plain document of D (the relay), which has the powers of a device's page at D.
import { launch, startServer, wait, HOSTS } from "./lab.mjs";
const variant = process.argv[2] ?? "site"; const flags = process.argv.slice(3);
const srv = await startServer(); const D = `http://${HOSTS[variant]}:${srv.port}`, A = `http://a.localhost:${srv.port}`;
const b = await launch(flags); const ctx = await b.newContext(); const p = await ctx.newPage();
await p.goto(A + "/?d=" + encodeURIComponent(D)); await p.evaluate(() => start());
const fr = p.frames().find((f) => f.url().startsWith(D + "/relay.html"));
const t = (f) => fr.evaluate(f).catch((e) => "THROWS " + e.message.slice(0, 90));
console.log(`variant=${variant} D=${HOSTS[variant]} flags=${flags.join(" ") || "-"}`);
console.log("parent.document.title        ->", await t(() => { try { return parent.document.title; } catch (e) { return e.name; } }));
console.log("new SharedWorker(app's file) ->", await t(() => { try { new SharedWorker(location.origin.replace(/\/\/[^:]+/, "//a.localhost") + "/shared.js"); return "constructed"; } catch (e) { return e.name; } }));
console.log("storage in the frame vs a tab:"); 
await t(() => { localStorage.setItem("k", "frame"); return 1; });
const tab = await ctx.newPage(); await tab.goto(D + "/tab.html"); console.log("   a tab at D reads the frame's localStorage ->", await tab.evaluate(() => localStorage.getItem("k")));
// requests from the frame to the app, with the app's cookies on it
srv.cookiesSeen.length = 0;
await t(async () => { const u = location.origin.replace(/\/\/[^:]+/, "//a.localhost"); await fetch(u + "/cookies?fetch-get", { credentials: "include", mode: "no-cors" }); await fetch(u + "/cookies?fetch-post", { method: "POST", body: "x", credentials: "include", mode: "no-cors" }); await new Promise((r) => { const i = new Image(); i.onload = i.onerror = r; i.src = u + "/cookies?img"; }); return 1; });
await wait(300);
for (const c of srv.cookiesSeen) console.log(`   ${c.method} ${c.path.replace("/cookies?", "")}: Sec-Fetch-Site=${c.site} cookies=${c.cookie ?? "none"}`);
// cookies for the parent domain
const before = await p.evaluate(() => document.cookie);
const tossed = await t(() => { document.cookie = "toss=1; Path=/; Domain=a.localhost"; return document.cookie; });
console.log("cookie for the app's host, set by the frame ->", "frame sees:", JSON.stringify(tossed), "| app's page sees:", JSON.stringify(await p.evaluate(() => document.cookie)), "(before:", JSON.stringify(before) + ")");
// navigating the top page
const topNav = async (gesture) => { if (gesture) await fr.evaluate(() => { document.body.style.cssText = "margin:0"; }); const pp = await ctx.newPage(); await pp.goto(A + "/?d=" + encodeURIComponent(D)); await pp.evaluate(() => start()); const f2 = pp.frames().find((f) => f.url().startsWith(D + "/relay.html"));
  await pp.evaluate(() => { const r = document.getElementById("relay"); r.style.cssText = "display:block;width:300px;height:200px"; }); if (gesture) await pp.mouse.click(100, 100);
  const res = await f2.evaluate(() => { try { top.location.href = "http://c.localhost:" + location.port + "/hijacked"; return "assigned"; } catch (e) { return e.name; } }); await wait(800); const u = pp.url(); await pp.close(); return res + " -> top is now " + u.replace(/:\d+/, ""); };
console.log("frame navigates the top page, no gesture   ->", await topNav(false));
console.log("frame navigates the top page, after a click ->", await topNav(true));
// process isolation: does the frame get a target of its own?
const cdp = await ctx.newCDPSession(p); const seen = []; cdp.on("Target.attachedToTarget", (e) => seen.push(e.targetInfo.type + " " + e.targetInfo.url.replace(/:\d+/, "").slice(0, 40))); await cdp.send("Target.setAutoAttach", { autoAttach: true, waitForDebuggerOnStart: false, flatten: true });
await p.evaluate(() => frame("/_zaet/desk/http/index.html")); await wait(1500); console.log("targets attached under the app's page (an out-of-process frame has one):", JSON.stringify(seen));
await b.close(); srv.close();
