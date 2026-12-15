// PROTOTYPE (#472). Question 2: the fetch stand-in: 100 MB each way, abort, errors; beside today's.
import { median, report, setup, sleep } from "./lib.mjs";

const KEEP = process.env.ONLY;
const N = Number(process.env.BYTES ?? 100_000_000);
const s = await setup();
const out = {};
try {
  for (const mode of ["plain", "shared"]) {
    const tab = await s.tab(mode, {
      person: "alice",
      shared: mode === "shared",
    });
    const r = {};
    await tab.evaluate(() => T.download(20_000_000));
    await tab.evaluate(() => T.upload(20_000_000));
    r.download = [];
    r.upload = [];
    for (let i = 0; i < Number(process.env.RUNS ?? 3); i += 1) {
      const d = await tab.evaluate((n) => T.download(n), N);
      r.download.push({
        ok: d.bytes === N,
        sha: d.sha.slice(0, 12),
        MBps: Math.round(N / 1e6 / (d.ms / 1000)),
      });
      const u = await tab.evaluate((n) => T.upload(n), N);
      r.upload.push({
        same: u.reply === u.expected,
        MBps: Math.round(N / 1e6 / (u.ms / 1000)),
      });
    }
    // Abort before the answer: the app holds the request.
    s.app.requests.clear();
    const heldBefore = s.app.requests.size;
    r.abortBeforeAnswer = await tab.evaluate(async () => {
      const c = new AbortController();
      const p = T.svc.fetch("/hold", { signal: c.signal }).then(
        () => "answered",
        (e) => `${e.name}`,
      );
      await T.sleep(300);
      c.abort();
      return p;
    });
    await sleep(500);
    r.heldAfterAbortBefore = s.app.requests.size;
    // Abort part-way through a body.
    const before = s.app.requests.size;
    r.abortMidBody = await tab.evaluate(async () => {
      const c = new AbortController();
      const response = await T.svc.fetch("/endless", { signal: c.signal });
      const reader = response.body.getReader();
      let got = 0;
      while (got < 5000) got += (await reader.read()).value.length;
      c.abort();
      return reader.read().then(
        () => "read ok",
        (e) => e.name,
      );
    });
    await sleep(800);
    r.requestsStillOpenAtApp = s.app.requests.size - before;
    // Abort a streamed upload.
    r.abortUpload = await tab.evaluate(async () => {
      const c = new AbortController();
      let sent = 0;
      const body = new ReadableStream({
        async pull(controller) {
          await T.sleep(20);
          sent += 1024;
          controller.enqueue(new Uint8Array(1024));
        },
      });
      const p = T.svc
        .fetch("/sink", {
          method: "POST",
          body,
          duplex: "half",
          signal: c.signal,
        })
        .then(
          () => "answered",
          (e) => e.name,
        );
      await T.sleep(400);
      c.abort();
      return p;
    });
    await sleep(800);
    r.sunkAborted = s.app.sunk.slice(-1)[0];
    r.requestsAfterAll = s.app.requests.size;
    // A TunnelError, with its name and fields.
    s.deployment.refuse("/sessions", 429, {
      error: "cap_reached",
      message: "too many",
      retry_after: 17,
    });
    r.tunnelError = await tab.evaluate(async () => {
      try {
        await T.serviceFor("capped").fetch("/small");
        return "no error";
      } catch (e) {
        return {
          isTunnelError: e instanceof T.TunnelError,
          name: e.name,
          retryAfter: e.retryAfter,
          message: e.message,
        };
      }
    });
    s.deployment.refuse("/sessions", 404, {
      error: "no_such_service",
      message: "no service",
    });
    r.noSuchService = await tab.evaluate(async () => {
      // A new tunnel, so that a session is asked for again.
      try {
        await T.serviceFor("other").fetch("/small");
        return "no error";
      } catch (e) {
        return { isTunnelError: e instanceof T.TunnelError, name: e.name };
      }
    });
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
console.log(s.logs);
await s.stop();
process.exit(0);
