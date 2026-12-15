// E2/E3: bytes from the app's SharedWorker, over ports handed across origins, to the worker at D; then the worker is stopped.
import { launch, startServer, wait, HOSTS } from "./lab.mjs";
const variant = process.argv[2] ?? "site"; const runs = +(process.argv[3] ?? 1); const flags = process.argv.slice(4);
const out = [];
for (let n = 1; n <= runs; n++) {
  const srv = await startServer(); const D = `http://${HOSTS[variant]}:${srv.port}`, A = `http://a.localhost:${srv.port}`;
  const b = await launch(flags); const ctx = await b.newContext(); const p = await ctx.newPage();
  const cdp = await ctx.newCDPSession(p); await cdp.send("ServiceWorker.enable");
  const r = { n };
  await p.goto(A + "/?d=" + encodeURIComponent(D)); await p.evaluate(() => start()); r.relayControlled = await p.frames().find((f) => f.url().includes("/relay.html")).evaluate(() => !!navigator.serviceWorker.controller);
  // the device's page, in a frame at D, loads its parts by URL
  await p.evaluate(() => frame("/_zaet/desk/http/index.html")); await wait(1200);
  const fr = p.frames().find((f) => f.url().includes("/_zaet/desk/http/index.html"));
  const probe = () => fr.evaluate(() => ({ app: window.APP_RAN === true, title: document.title, color: getComputedStyle(document.getElementById("p")).color, img: document.getElementById("img").naturalWidth }));
  r.first = fr ? await probe() : "no frame";
  // a stream, 30 chunks of 1 KiB, 50 ms apart, read to the end
  const readAll = (n) => fr.evaluate(async (n) => { let c = 0, bytes = 0, err = null; try { const res = await fetch("./stream.bin?n=" + n + "&t=" + Math.random()); const rd = res.body.getReader(); for (;;) { const x = await rd.read(); if (x.done) break; c++; bytes += x.value.length; } } catch (e) { err = e.name + ": " + e.message; } return { c, bytes, err }; }, n);
  r.stream = await readAll(10);
  // stop every worker, then ask for new parts of the same page
  await cdp.send("ServiceWorker.stopAllWorkers"); await wait(300);
  const t0 = Date.now();
  r.afterStop = await fr.evaluate(async () => { const o = {}; for (const f of ["style.css?2", "app.js?2", "pic.svg?2"]) { try { const res = await fetch("./" + f); o[f] = res.status + " " + (await res.text()).slice(0, 20).replace(/\n/g, ""); } catch (e) { o[f] = "ERR " + e.message; } } return o; });
  r.afterStopMs = Date.now() - t0; r.askedTheApp = await p.evaluate(() => window.answered);
  // a new link tag after the stop, by the browser's own subresource path
  r.link = await fr.evaluate(() => new Promise((res) => { const l = document.createElement("link"); l.rel = "stylesheet"; l.href = "./style.css?3"; l.onload = () => res("loaded"); l.onerror = () => res("error"); document.head.append(l); }));
  // stopped in the middle of a stream
  const reading = fr.evaluate(async () => { let c = 0, err = null, done = false; try { const res = await fetch("./stream.bin?n=40&t=" + Math.random()); const rd = res.body.getReader(); for (;;) { const x = await rd.read(); if (x.done) { done = true; break; } c++; window.chunks = c; } } catch (e) { err = e.name + ": " + e.message; } return { c, err, done }; });
  await wait(600); const before = await fr.evaluate(() => window.chunks); await cdp.send("ServiceWorker.stopAllWorkers");
  r.midStream = await Promise.race([reading, wait(8000).then(() => "HUNG after 8 s")]); r.midStream = { ...(typeof r.midStream === "string" ? { result: r.midStream } : r.midStream), chunksBeforeStop: before };
  const st = await p.evaluate(() => stats()); r.sharedWorker = st;
  // and once more: new parts after the mid-stream stop
  r.afterMid = await fr.evaluate(async () => { try { const res = await fetch("./app.js?9"); return res.status; } catch (e) { return "ERR " + e.message; } });
  r.serverSaw = srv.log.filter((l) => l.startsWith("D-SERVER") || l.startsWith("APP-SERVER")); r.swLog = srv.log.filter((l) => l.startsWith("SW")).length;
  out.push(r); await b.close(); srv.close();
}
console.log(`variant=${variant} runs=${runs} flags=${flags.join(" ") || "-"}`); for (const r of out) console.log(JSON.stringify(r));
