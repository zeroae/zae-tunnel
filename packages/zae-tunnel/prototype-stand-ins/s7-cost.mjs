// PROTOTYPE (#472). Question 7: the cost of the SharedWorker beside today's client in the page.
import { median, report, setup, sleep } from "./lib.mjs";

const q = (xs, p) =>
  [...xs].sort((a, b) => a - b)[
    Math.min(xs.length - 1, Math.floor(xs.length * p))
  ];
const stat = (xs) => ({
  n: xs.length,
  median: +median(xs).toFixed(2),
  p95: +q(xs, 0.95).toFixed(2),
  min: +Math.min(...xs).toFixed(2),
});
const s = await setup();
const out = { plain: {}, shared: {} };
try {
  const tabs = {
    plain: await s.tab("plain", { person: "dave", shared: false }),
    shared: await s.tab("shared", { person: "erin", shared: true }),
  };
  for (const m of ["plain", "shared"]) {
    await tabs[m].evaluate(() => T.firstByte());
    await tabs[m].evaluate(() => T.download(20_000_000));
    await tabs[m].evaluate(() => T.upload(20_000_000));
  }
  // First byte over a warm session, interleaved.
  const warm = { plain: [], shared: [] };
  for (let i = 0; i < 40; i += 1)
    for (const m of ["plain", "shared"])
      warm[m].push((await tabs[m].evaluate(() => T.firstByte())).head);
  // First byte that starts a session: a tunnel of its own each time.
  const cold = { plain: [], shared: [] };
  for (let i = 0; i < 20; i += 1) {
    for (const m of ["plain", "shared"]) {
      cold[m].push(
        await tabs[m].evaluate(async (name) => {
          const t0 = performance.now();
          const r = await T.serviceFor(name).fetch("/small");
          const head = performance.now() - t0;
          await r.text();
          return head;
        }, `cold-${m}-${i}`),
      );
    }
  }
  // A WebSocket round trip of 64 bytes and of 16 KB.
  const rtt = { plain: {}, shared: {} };
  for (const m of ["plain", "shared"]) {
    rtt[m] = await tabs[m].evaluate(async () => {
      const { ws, log } = T.ws();
      await log.opened;
      const run = async (size, n) => {
        const data = new Uint8Array(size);
        const times = [];
        for (let i = 0; i < n; i += 1) {
          const got = new Promise((r) =>
            ws.addEventListener("message", r, { once: true }),
          );
          const t0 = performance.now();
          ws.send(data);
          await got;
          times.push(performance.now() - t0);
        }
        return times;
      };
      await run(64, 20);
      const small = await run(64, 300);
      const big = await run(16384, 100);
      ws.close();
      return { small, big };
    });
  }
  // 100 MB each way, interleaved, 4 runs.
  const big = { plain: { down: [], up: [] }, shared: { down: [], up: [] } };
  const N = 100_000_000;
  for (let i = 0; i < 4; i += 1) {
    for (const m of ["plain", "shared"]) {
      big[m].down.push(
        Math.round(
          N /
            1e6 /
            ((await tabs[m].evaluate((n) => T.download(n), N)).ms / 1000),
        ),
      );
      big[m].up.push(
        Math.round(
          N / 1e6 / ((await tabs[m].evaluate((n) => T.upload(n), N)).ms / 1000),
        ),
      );
    }
  }
  for (const m of ["plain", "shared"]) {
    out[m] = {
      firstByteWarmMs: stat(warm[m]),
      firstByteStartsSessionMs: stat(cold[m]),
      wsRoundTrip64BMs: stat(rtt[m].small),
      wsRoundTrip16KBMs: stat(rtt[m].big),
      MBps100MBDown: big[m].down,
      MBps100MBUp: big[m].up,
    };
  }
  for (const k of Object.keys(out.plain))
    report(k, { plain: out.plain[k], shared: out.shared[k] });
} catch (e) {
  console.log("FAILED", e);
}
console.log(s.logs);
await s.stop();
process.exit(0);
