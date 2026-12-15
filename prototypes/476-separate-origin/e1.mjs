// E1: is a worker at D shared between a tab at D and a frame of D inside the app's page? Which registrations exist, and does a frame get controlled?
import { launch, startServer, wait, HOSTS } from "./lab.mjs";
const flags = process.argv.slice(3);
const variant = process.argv[2] ?? "site";
const srv = await startServer(); const D = `http://${HOSTS[variant]}:${srv.port}`, A = `http://a.localhost:${srv.port}`;
const b = await launch(flags);
const askId = (fr) => fr.evaluate(() => new Promise((r) => { const c = navigator.serviceWorker.controller; if (!c) return r(null); navigator.serviceWorker.addEventListener("message", (e) => e.data.type === "id" && r(e.data.id)); c.postMessage({ type: "id" }); setTimeout(() => r("timeout"), 3000); }));
const regs = (fr) => fr.evaluate(async () => (await navigator.serviceWorker.getRegistrations()).length);
async function topTab(ctx) { const t = await ctx.newPage(); await t.goto(D + "/tab.html"); await t.waitForFunction(() => document.title === "registered" && navigator.serviceWorker.controller, null, { timeout: 8000 }).catch(() => {}); return t; }
async function appWithRelay(ctx) { const p = await ctx.newPage(); await p.goto(A + "/?d=" + encodeURIComponent(D)); await p.evaluate(() => start()); return [p, p.frames().find((f) => f.url().startsWith(D + "/relay.html"))]; }
console.log(`variant=${variant} D=${HOSTS[variant]} flags=${flags.join(" ") || "-"}`);
// X: registered in a tab at D first, then framed in the app
let ctx = await b.newContext(); const t = await topTab(ctx); const idTop = await askId(t); console.log("X top-level tab: regs", await regs(t), "id", idTop);
try { const [p, fr] = await appWithRelay(ctx); console.log("X then framed: controlled", !!(await fr.evaluate(() => !!navigator.serviceWorker.controller)), "regs seen", await regs(fr), "same worker as the tab:", (await askId(fr)) === idTop); } catch (e) { console.log("X then framed: FAILED", e.message.split("\n")[0]); }
await ctx.close();
// Y: registered in the frame first, then a tab at D
ctx = await b.newContext();
try { const [p, fr] = await appWithRelay(ctx); const idF = await askId(fr); console.log("Y frame first: regs", await regs(fr), "id", idF);
  const t2 = await topTab(ctx); console.log("Y then a tab at D: regs seen", await regs(t2), "same worker as the frame:", (await askId(t2)) === idF); } catch (e) { console.log("Y frame first: FAILED", e.message.split("\n")[0]); }
await ctx.close(); await b.close(); srv.close();
