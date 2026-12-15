// PROTOTYPE (#472). Question 1, flow control: a busy main thread and a reader that stops.
// Does the device stop sending, and does memory in the SharedWorker stay bounded?
import { setup, report, sleep, workerHeap, mb } from "./lib.mjs";

const BUSY = Number(process.env.BUSY ?? 5000);
const s = await setup();
const out = {};
try {
  for (const mode of ["plain", "shared"]) {
    const tab = await s.tab(mode, { person: "alice", shared: mode === "shared" });
    await tab.evaluate(() => T.name(() => T.svc.fetch("/small")));
    const r = {};
    // --- a WebSocket whose page is busy
    await tab.evaluate(async () => {
      const { ws, log } = T.ws();
      window.__flood = { ws, log, bytes: 0 };
      await log.opened;
      ws.addEventListener("message", (e) => (window.__flood.bytes += e.data.byteLength));
      ws.send("flood");
    });
    await sleep(1500);
    const sent0 = s.app.flood.sent;
    const rate = (await (async () => { const a = s.app.flood.sent; await sleep(1000); return s.app.flood.sent - a; })());
    const heap0 = mode === "shared" ? (await workerHeap(s.debugPort)).usedSize : null;
    r.rateWhileReadingMBps = Math.round(rate / 1e6);
    const busy = tab.evaluate((ms) => { const t = performance.now(); while (performance.now() - t < ms); return window.__flood.bytes; }, BUSY);
    await sleep(300);
    const samples = [];
    for (let i = 0; i < 4; i += 1) {
      await sleep(BUSY / 5);
      samples.push({ sentMB: +mb(s.app.flood.sent - sent0), heapMB: mode === "shared" ? +mb((await workerHeap(s.debugPort)).usedSize - heap0) : null });
    }
    await busy;
    r.duringBusy = samples;
    r.sentByAppDuringBusyMB = +mb(s.app.flood.sent - sent0 - rate * 0);
    r.pageReceivedAfterBusyMB = +mb(await tab.evaluate(() => window.__flood.bytes));
    await sleep(1000);
    r.peakUnreadInPageMB = mode === "shared" ? +mb(await tab.evaluate(() => Math.max(0, ...[...T.link.streams.values()].map((x) => x.peakUnread)))) : null;
    await tab.evaluate(() => (window.__flood.ws.close(), window.__flood.log.closed));
    // --- a fetch response that is not read
    const before = s.app.source.sent;
    const heapB = mode === "shared" ? (await workerHeap(s.debugPort)).usedSize : null;
    await tab.evaluate(async () => {
      window.__r = await T.svc.fetch("/source/300000000");
    });
    await sleep(3000);
    r.unreadFetchAppSentMB = +mb(s.app.source.sent - before);
    r.unreadFetchHeapGrowthMB = mode === "shared" ? +mb((await workerHeap(s.debugPort)).usedSize - heapB) : null;
    await tab.evaluate(() => window.__r.body.cancel());
    await sleep(500);
    r.unreadFetchAfterCancelMore = +mb(s.app.source.sent - before - (r.unreadFetchAppSentMB * 1e6));
    r.appRequestsOpenAfter = s.app.requests.size;
    out[mode] = r;
    await tab.close();
    s.deployment.endSessions();
    await sleep(500);
  }
  for (const k of Object.keys(out.plain)) report(k, { plain: out.plain[k], shared: out.shared[k] });
} catch (e) {
  console.log("FAILED", e);
}
await s.stop();
process.exit(0);
