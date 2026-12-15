// Point 7: two people in one browser. node p7.mjs
import { launch, startLab, openApp, reportFrame, reportUp, docName, wait, until } from "./lab.mjs";
const n = (b, p, t, s) => docName(b, p, t, s);
console.log("=== names: SHA-256 of broker, person, tunnel, service, in base 32, lower case (each is 52 characters, a DNS label allows 63)");
for (const [what, args] of [["alice, desk, files", ["broker.test", "alice", "desk", "files"]], ["bob,   desk, files", ["broker.test", "bob", "desk", "files"]], ["alice, desk, other", ["broker.test", "alice", "desk", "other"]], ["alice, lap,  files", ["broker.test", "alice", "lap", "files"]], ["alice at another broker", ["broker.example", "alice", "desk", "files"]]]) console.log(`   ${what.padEnd(26)} ${n(...args)}  (${n(...args).length})`);
console.log("   all five differ:", new Set([["broker.test", "alice", "desk", "files"], ["broker.test", "bob", "desk", "files"], ["broker.test", "alice", "desk", "other"], ["broker.test", "alice", "lap", "files"], ["broker.example", "alice", "desk", "files"]].map((a) => n(...a))).size === 5);

const lab = await startLab(); const b = await launch(); const ctx = await b.newContext();
const cfg = { docs: lab.docs("site") };
const nameA = n("broker.test", "alice", "desk", "files"), nameB = n("broker.test", "bob", "desk", "files");
const open = async (page, url) => { await page.evaluate(([u]) => { document.querySelectorAll("iframe").forEach((f) => f.remove()); show(u); }, [url]); await until(async () => { const f = page.frames().find((x) => /^[a-z2-7]{52}\./.test(new URL(x.url() || "http://x").hostname) && !x.url().includes("relay")); try { return f && await f.evaluate(() => !!window.__painted); } catch { return false; } }); await wait(200); return page.frames().find((x) => /^[a-z2-7]{52}\./.test(new URL(x.url() || "http://x").hostname) && !x.url().includes("relay")); };
console.log("=== one browser (one context, one SharedWorker), one person at a time");
const pa = await openApp(lab, ctx, { person: "alice", cfg });
let fa = await open(pa, "/_zaet/desk/files/index.html"); await fa.evaluate(() => { localStorage.setItem("note", "alice's note"); document.cookie = "who=alice"; });
console.log("   alice's report is at", new URL(fa.url()).hostname === nameA + ".b.localhost" ? "the name for alice" : "?? " + fa.url(), "and wrote localStorage note='alice's note'");
await pa.evaluate(() => signin(null));                       // alice signs out
const pb = await openApp(lab, ctx, { person: "bob", cfg });  // another tab of the same browser: bob signs in
let fb = await open(pb, "/_zaet/desk/files/index.html");
console.log("   bob's report is at", new URL(fb.url()).hostname === nameB + ".b.localhost" ? "the name for bob" : "?? " + fb.url(), "| what it reads of localStorage note:", JSON.stringify(await fb.evaluate(() => localStorage.getItem("note"))));
await fb.evaluate(() => localStorage.setItem("note", "bob's note"));
await pb.evaluate(() => signin(null)); await pa.evaluate(() => signin("alice"));
fa = await open(pa, "/_zaet/desk/files/index.html");
console.log("   alice again: her localStorage note is", JSON.stringify(await fa.evaluate(() => localStorage.getItem("note"))), "(bob wrote his own at his name)");
console.log("   shared worker, who the wrapper believed each time:", JSON.stringify(lab.S.events.filter((e) => e.who === "wrapper" && e.ev === "no-person")), "(none means every wrapper found its person)");

console.log("=== both people signed in at once (two tabs of one browser), the wrapper of a frame and of a tab");
await pb.evaluate(() => signin("bob"));
let fa2 = await open(pa, "/_zaet/desk/files/index.html").catch(() => null);
const wf = pa.frames().find((x) => x !== pa.mainFrame() && x.url().includes("/_zaet/desk/files/index.html") && x.url().startsWith("http://a.localhost"));
console.log("   alice's page, a frame, as ADR-0004-005 decision 6 has it (the one person signed in over all tabs):", JSON.stringify(await wf?.evaluate(() => document.body.innerText.slice(0, 60) + " | phase " + window.__state?.phase).catch(() => "?")));
await pa.close(); await pb.close();
// the proposed change: the worker asks the embedding page who it is
const lab2 = await startLab(); const b2 = await launch(); const ctx2 = await b2.newContext(); const cfg2 = { docs: lab2.docs("site"), useParent: true };
const qa = await openApp(lab2, ctx2, { person: "alice", cfg: cfg2 }); const qb = await openApp(lab2, ctx2, { person: "bob", cfg: cfg2 });
const ga = await open(qa, "/_zaet/desk/files/index.html"); const gb = await open(qb, "/_zaet/desk/files/index.html");
console.log("   event.clientId that the worker saw on the frame's navigation (so it cannot tell which tab embeds it):", JSON.stringify(lab2.S.events.filter((e) => e.ev === "appsw-who").map((e) => ({ clientId: e.clientId.slice(0, 8), person: e.person }))));
console.log("   CHANGE: the wrapper in a frame asks the page that embeds it (same origin) who it is. Both signed in at once: alice's frame is at", new URL(ga?.url() ?? "http://x").hostname === nameA + ".b.localhost" ? "alice's name" : "?? " + ga?.url(), "| bob's frame is at", new URL(gb?.url() ?? "http://x").hostname === nameB + ".b.localhost" ? "bob's name" : "?? " + gb?.url());
await qa.evaluate(() => { const a = document.createElement("a"); a.id = "open"; a.href = "/_zaet/desk/files/index.html"; a.target = "_blank"; a.textContent = "x"; document.body.append(a); });
const [tab] = await Promise.all([ctx2.waitForEvent("page"), qa.click("#open")]); await wait(2500);
console.log("   CHANGE: a link opened in a tab of its own, both signed in: the tab shows", JSON.stringify(await tab.evaluate(() => document.body.innerText.slice(0, 50) + " | phase " + window.__state?.phase)), "(a request that leads to no tab: decision 6 holds, 401 'sign-in needed')");
await b.close(); await lab.close(); await b2.close(); await lab2.close();
