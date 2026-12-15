// PROTOTYPE (#472). Question 1, flow control: a busy main thread and a reader that stops.
// Does the device stop sending, and does memory in the SharedWorker stay bounded?
import { mb, report, setup, sleep, workerHeap } from "./lib.mjs";

const BUSY = Number(process.env.BUSY ?? 5000);
const s = await setup();
const out = {};
try {
  for (const mode of ["plain", "shared"]) {
    const tab = await s.tab(mode, {
      person: "alice",
      shared: mode === "shared",
    });
    await tab.evaluate(() => T.name(() => T.svc.fetch("/small")));
    const r = {};
    // --- a WebSocket whose page is busy, REPEAT times
    r.busy = [];
    for (let i = 0; i < Number(process.env.REPEAT ?? 10); i += 1) {
      await tab.evaluate(async () => {
        const { ws, log } = T.ws();
        window.__flood = { ws, log, bytes: 0 };
        await log.opened;
        ws.addEventListener(
          "message",
          (e) => (window.__flood.bytes += e.data.byteLength),
        );
        ws.send("flood");
      });
      await sleep(800);
      const heap0 =
        mode === "shared" ? (await workerHeap(s.debugPort)).usedSize : 0;
      const sentAtBusy = s.app.flood.sent;
      const busy = tab.evaluate((ms) => {
        const t = performance.now();
        while (performance.now() - t < ms);
        return 1;
      }, BUSY);
      await sleep(300);
      let heapMax = 0;
      for (let k = 0; k < 3; k += 1) {
        await sleep(BUSY / 5);
        if (mode === "shared")
          heapMax = Math.max(
            heapMax,
            (await workerHeap(s.debugPort)).usedSize - heap0,
          );
      }
      const during = s.app.flood.sent - sentAtBusy;
      await busy;
      await sleep(300);
      const unread =
        mode === "shared"
          ? await tab.evaluate(() =>
              Math.max(
                0,
                ...[...T.link.streams.values()].map((x) => x.peakUnread),
              ),
            )
          : 0;
      r.busy.push({
        appSentDuringBusyMB: +mb(during),
        workerHeapGrowthMB: +mb(heapMax),
        peakUnreadInPageMB: +mb(unread),
      });
      await tab.evaluate(
        () => (window.__flood.ws.close(), window.__flood.log.closed),
      );
    }
    r.busySummary = {
      runs: r.busy.length,
      appSentLessThan1MB: r.busy.filter((x) => x.appSentDuringBusyMB < 1)
        .length,
      maxAppSentMB: Math.max(...r.busy.map((x) => x.appSentDuringBusyMB)),
      maxWorkerHeapGrowthMB: Math.max(
        ...r.busy.map((x) => x.workerHeapGrowthMB),
      ),
      maxPeakUnreadMB: Math.max(...r.busy.map((x) => x.peakUnreadInPageMB)),
    };
    delete r.busy;
    // --- a fetch response that is not read
    const before = s.app.source.sent;
    const heapB =
      mode === "shared" ? (await workerHeap(s.debugPort)).usedSize : null;
    await tab.evaluate(async () => {
      window.__r = await T.svc.fetch("/source/300000000");
    });
    await sleep(3000);
    r.unreadFetchAppSentMB = +mb(s.app.source.sent - before);
    r.unreadFetchHeapGrowthMB =
      mode === "shared"
        ? +mb((await workerHeap(s.debugPort)).usedSize - heapB)
        : null;
    await tab.evaluate(() => window.__r.body.cancel());
    await sleep(500);
    r.unreadFetchAfterCancelMore = +mb(
      s.app.source.sent - before - r.unreadFetchAppSentMB * 1e6,
    );
    r.appRequestsOpenAfter = s.app.requests.size;
    out[mode] = r;
    await tab.close();
    s.deployment.endSessions();
    await sleep(500);
  }
  for (const k of Object.keys(out.plain))
    report(k, { plain: out.plain[k], shared: out.shared[k] });
} catch (e) {
  console.log("FAILED", e);
}
await s.stop();
process.exit(0);
