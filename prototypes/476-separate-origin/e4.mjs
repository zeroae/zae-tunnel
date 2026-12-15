// E4: how it starts. A frame before anything is registered; a link opened in a tab of its own, with and without the app's page open; a confining header on the worker's answer.
import { launch, startServer, wait, HOSTS } from "./lab.mjs";
const variant = process.argv[2] ?? "site"; const flags = process.argv.slice(3);
const parts = (fr) => fr.evaluate(() => ({ title: document.title, app: window.APP_RAN === true, color: document.getElementById("p") ? getComputedStyle(document.getElementById("p")).color : null, body: document.body.innerText.slice(0, 40), origin: location.origin })).catch((e) => "ERR " + e.message.slice(0, 60));
console.log(`variant=${variant} flags=${flags.join(" ") || "-"}`);
{ // 1. cold frame: no relay, nothing registered
  const srv = await startServer(); const D = `http://${HOSTS[variant]}:${srv.port}`, A = `http://a.localhost:${srv.port}`; const b = await launch(flags); const ctx = await b.newContext(); const p = await ctx.newPage();
  await p.goto(A + "/?d=" + encodeURIComponent(D)); await p.evaluate(() => frame("/_zaet/desk/http/index.html")); await wait(7000);
  const fr = p.frames().find((f) => f.url().includes("/_zaet/")); console.log("1 cold frame, no relay frame, 7 s:", JSON.stringify(await parts(fr)), "server:", srv.log.filter((l) => l.startsWith("D-SERVER")).length, "boot hits;", srv.log.filter((l) => l.startsWith("SW")).length, "worker requests");
  await b.close(); srv.close(); }
{ // 2. a link opened in a tab of its own, the app's page open in another tab, with its relay
  const srv = await startServer(); const D = `http://${HOSTS[variant]}:${srv.port}`, A = `http://a.localhost:${srv.port}`; const b = await launch(flags); const ctx = await b.newContext(); const p = await ctx.newPage();
  await p.goto(A + "/?d=" + encodeURIComponent(D)); await p.evaluate(() => start());
  const t = await ctx.newPage(); await t.goto(D + "/_zaet/desk/http/index.html"); await wait(7000); console.log("2 tab of its own at D, the app's page open in another tab:", JSON.stringify(await parts(t.mainFrame())), "| need-port answered by the app:", await p.evaluate(() => window.answered)); 
  await b.close(); srv.close(); }
{ // 3. the same with the app's page closed
  const srv = await startServer(); const D = `http://${HOSTS[variant]}:${srv.port}`, A = `http://a.localhost:${srv.port}`; const b = await launch(flags); const ctx = await b.newContext(); const p = await ctx.newPage();
  await p.goto(A + "/?d=" + encodeURIComponent(D)); await p.evaluate(() => start()); await p.close();
  const t = await ctx.newPage(); await t.goto(D + "/_zaet/desk/http/index.html"); await wait(7000); console.log("3 tab of its own at D, the app's page closed:", JSON.stringify(await parts(t.mainFrame())));
  await b.close(); srv.close(); }
{ // 4. a confining header on the answer to a navigation, in a frame, and in a tab
  const srv = await startServer({ confine: true }); const D = `http://${HOSTS[variant]}:${srv.port}`, A = `http://a.localhost:${srv.port}`; const b = await launch(flags); const ctx = await b.newContext(); const p = await ctx.newPage();
  await p.goto(A + "/?d=" + encodeURIComponent(D)); await p.evaluate(() => start()); await p.evaluate(() => frame("/_zaet/desk/http/index.html")); await wait(2500);
  const fr = p.frames().find((f) => f.url().includes("/_zaet/desk/")); const o = await parts(fr);
  console.log("4 confined frame at D:", JSON.stringify(o), "| the server of D saw", srv.log.filter((l) => l.startsWith("D-SERVER")).map((l) => l.replace(/ site=.*dest=/, " dest=")).join("; ") || "nothing", "| worker requests:", srv.log.filter((l) => l.startsWith("SW")).map((l) => l.slice(3)).join("; "));
  await b.close(); srv.close(); }
