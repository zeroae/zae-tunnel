// E6: the app's own sandbox attribute on a frame of D. At a separate origin, allow-same-origin gives the frame D's origin, not the app's.
import { launch, startServer, wait, HOSTS } from "./lab.mjs";
const variant = process.argv[2] ?? "site";
const srv = await startServer(); const D = `http://${HOSTS[variant]}:${srv.port}`, A = `http://a.localhost:${srv.port}`;
const b = await launch(); const ctx = await b.newContext(); const p = await ctx.newPage();
await p.goto(A + "/?d=" + encodeURIComponent(D)); await p.evaluate(() => start());
console.log(`variant=${variant}`);
for (const attr of ["allow-scripts allow-same-origin", "allow-scripts allow-same-origin allow-top-navigation-by-user-activation", "allow-scripts"]) {
  await p.evaluate(() => document.getElementById("dev")?.remove()); srv.log.length = 0;
  await p.evaluate((a) => frame("/_zaet/desk/http/index.html", a), attr); await wait(2000);
  const fr = p.frames().find((f) => f.url().includes("/_zaet/desk/http/index.html"));
  const r = await fr.evaluate(() => ({ app: window.APP_RAN === true, color: document.getElementById("p") && getComputedStyle(document.getElementById("p")).color, origin: window.origin })).catch((e) => "ERR " + e.message.slice(0, 50));
  const nav = await fr.evaluate(() => { try { top.location.href = "http://c.localhost/x"; return "assigned"; } catch (e) { return e.name; } }).catch((e) => "ERR"); await wait(500);
  const win = await fr.evaluate(() => { const w = window.open("about:blank"); return w ? "opened" : "null"; }).catch((e) => "ERR");
  console.log(`sandbox="${attr}":`, JSON.stringify(r), "| top.location ->", nav, "(top now " + p.url().replace(/:\d+/, "") + ")", "| window.open ->", win, "| worker log lines for the parts:", srv.log.filter((l) => /style.css|app.js/.test(l)).length);
  if (!p.url().startsWith(A)) { await p.goto(A + "/?d=" + encodeURIComponent(D)); await p.evaluate(() => start()); }
}
await b.close(); srv.close();
