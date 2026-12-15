// Point 6: the fallback. (a) third-party storage really blocked, (b) the document host not answering, (c) answering 404.
// node p6.mjs [runs=10]
import fs from "node:fs"; import os from "node:os"; import path from "node:path";
import { launch, launchBlocking, startLab, openApp, wait, until } from "./lab.mjs";
const runs = +(process.argv[2] ?? 10);
const med = (a) => a.slice().sort((x, y) => x - y)[Math.floor(a.length / 2)];
const summary = (a) => `${a.join(",")} (median ${med(a)}, max ${Math.max(...a)})`;

// ---- (a) first prove that the blocking is on
const only = process.argv[3];
if (!only) console.log("=== (a) third-party storage blocked in the browser");
if (!only) for (const [label, mk] of [["default profile (Playwright's context)", async () => { const b = await launch(); return { ctx: await b.newContext(), close: () => b.close() }; }], ["profile whose Preferences set cookie_controls_mode=1 and block_third_party_cookies=true (storage partitioning ON, as in a user's Chromium)", async () => { const dir = fs.mkdtempSync(path.join(os.tmpdir(), "p478-blocking-")); const ctx = await launchBlocking(dir); return { ctx, close: async () => { await ctx.close(); fs.rmSync(dir, { recursive: true, force: true }); } }; }], ["the same profile with ThirdPartyStoragePartitioning switched OFF (Playwright's default)", async () => { const dir = fs.mkdtempSync(path.join(os.tmpdir(), "p478-blocking-")); const ctx = await launchBlocking(dir, { partitioning: false }); return { ctx, close: async () => { await ctx.close(); fs.rmSync(dir, { recursive: true, force: true }); } }; }]]) {
  const lab = await startLab(); const { ctx, close } = await mk(); const page = await openApp(lab, ctx, { cfg: { docs: lab.docs("site") } });
  const r = await page.evaluate((u) => new Promise((res) => { addEventListener("message", (e) => { if (e.data?.type === "probe") res(e.data.r); }); const i = document.createElement("iframe"); i.src = u; document.body.append(i); setTimeout(() => res("no answer"), 5000); }), `http://x.b.localhost:${lab.PD}/_zaet-host/probe.html`);
  const first = await page.evaluate(() => { try { localStorage.setItem("k", "v"); document.cookie = "own=1"; return "first-party localStorage works, first-party cookie: " + document.cookie; } catch (e) { return "first-party " + e.name; } });
  console.log(` ${label}\n   a third-party frame at x.b.localhost, in the app's page: ${JSON.stringify(r)}\n   (control) ${first}`);
  await close(); await lab.close();
}

// ---- the cases
const CASES = [
  { id: "blocked", label: "third-party cookies blocked (Preferences), storage partitioning ON", blocking: true },
  { id: "blocked-off", label: "third-party cookies blocked (Preferences), storage partitioning OFF", blocking: true, partitioning: false },
  { id: "refuse", label: "document host: connection refused", mode: "refuse" },
  { id: "nxdomain", label: "document host: a name that does not resolve (*.nxdomain.invalid)", variant: "dead-name" },
  { id: "hang", label: "document host: accepts the connection and never answers", mode: "hang" },
  { id: "404", label: "document host: answers 404 for our files", mode: "404" },
];
async function once(c, remember) {
  const lab = await startLab(); let ctx, close;
  if (c.blocking) { const dir = fs.mkdtempSync(path.join(os.tmpdir(), "p478-blocking-")); ctx = await launchBlocking(dir, { partitioning: c.partitioning !== false }); close = async () => { await ctx.close(); fs.rmSync(dir, { recursive: true, force: true }); }; } else { const b = await launch(); ctx = await b.newContext(); close = () => b.close(); }
  const page = await openApp(lab, ctx, { cfg: { docs: lab.docs(c.variant ?? "site"), remember } });
  if (c.mode) await lab.setDocMode(c.mode);
  const confinedFrame = async (frag) => { for (const f of page.frames().filter((x) => x.url().includes(frag) && x !== page.mainFrame())) { const r = await probeFrame(f); if (r) return r; } return null; };
  const probeFrame = async (f) => { try { return await f.evaluate(() => (document.readyState === "complete" && document.querySelector("h1") ? { origin: String(window.origin), css: getComputedStyle(document.querySelector("h1")).color, js: window.APP_RAN === true, wrapper: !!window.__state } : null)); } catch { return null; } };
  const show = async (url, id, frag) => { const t0 = Date.now(); await page.evaluate(([u, i]) => show(u, i), [url, id]); const st = await until(async () => confinedFrame(frag), 15000, 25); return { ms: Date.now() - t0, state: st }; };
  const d0 = lab.S.device.length;
  const first = await show("/_zaet/desk/files/index.html", "f1", "/index.html");
  const dev1 = lab.S.device.slice(d0).filter((d) => d.path === "/index.html").length;
  const relay = lab.S.events.find((e) => e.who === "wrapper" && e.ev === "relay");
  const second = await show("/_zaet/desk/files/sub/page.html", "f2", "/sub/page.html");
  const relay2 = lab.S.events.filter((e) => e.who === "wrapper" && e.ev === "relay").length;
  const out = { first: first.ms, second: second.ms, confined1: first.state && { origin: first.state.origin, css: first.state.css, js: first.state.js }, confined2: second.state?.origin === "null", at2: second.state?.origin !== "null" && !!second.state, noticedAfter: relay?.ms, reason: relay?.reason, indexRequestsAtDevice: dev1, wrapperRelayAttempts: relay2, remembered: lab.S.events.some((e) => e.ev === "host-remembered-down") };
  await close(); await lab.close(); return out;
}
for (const c of CASES.filter((c) => !only || c.id === only)) for (const remember of [false, true]) {
  const rs = []; for (let i = 0; i < runs; i++) rs.push(await once(c, remember));
  console.log(`=== ${c.label} | remembered between documents: ${remember ? "yes (60 s)" : "no"} | ${runs} runs`);
  console.log(`   the wrapper noticed after (ms): ${summary(rs.map((r) => r.noticedAfter ?? -1))} | reason: ${rs[0].reason}`);
  console.log(`   first document shown confined after show() (ms): ${summary(rs.map((r) => r.first))} | shown confined (opaque origin, no styles, no script of the report): ${rs.filter((r) => r.confined1 && r.confined1.origin === "null" && r.confined1.css === "rgb(0, 0, 0)" && !r.confined1.js).length}/${runs}, shown at the document host: ${rs.filter((r) => r.confined1 && r.confined1.origin !== "null" && r.confined1.js).length}/${runs} | requests for index.html at the device: ${[...new Set(rs.map((r) => r.indexRequestsAtDevice))].join("/")}`);
  console.log(`   second document, another URL, shown confined after (ms): ${summary(rs.map((r) => r.second))} | shown confined: ${rs.filter((r) => r.confined2).length}/${runs}, at the document host: ${rs.filter((r) => r.at2).length}/${runs} | wrapper tried the document host again: ${rs.filter((r) => r.wrapperRelayAttempts > 1).length}/${runs} | answered directly because the failure was remembered: ${rs.filter((r) => r.remembered).length}/${runs}`);
}
