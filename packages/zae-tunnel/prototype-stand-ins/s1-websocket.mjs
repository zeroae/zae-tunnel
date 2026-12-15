// PROTOTYPE (#472). Question 1: the WebSocket stand-in over the port, beside today's client.
//   node s1-websocket.mjs            both, shared and plain
import { mb, report, setup, sleep, workerHeap } from "./lib.mjs";

const cases = {
  /** Text and binary both ways, a subprotocol. */
  basics: async () => {
    const { ws, log } = T.ws("/websocket", ["proto-a", "proto-b"]);
    await log.opened;
    const text = "héllo ✓ wörld";
    ws.send(text);
    ws.send(new Uint8Array([0, 1, 2, 255]));
    ws.send(new Uint8Array([9, 8, 7]).buffer);
    ws.send(new Blob(["blob!"]));
    while (log.messages.length < 4) await T.sleep(10);
    ws.close(1000);
    await log.closed;
    return {
      text: log.messages[0] === text,
      bin: [...new Uint8Array(log.messages[1])].join(),
      buf: [...new Uint8Array(log.messages[2])].join(),
      blob: new TextDecoder().decode(log.messages[3]),
      protocol: log.protocol,
      encryptionBefore: log.encryptionBefore,
      encryptionAtOpen: log.encryptionAtOpen,
      events: log.events.join(),
    };
  },
  /** Large messages intact, by checksum; many small ones in order. */
  large: async () => {
    const { ws, log } = T.ws();
    await log.opened;
    const sums = [];
    for (const n of [1_000_000, 5_000_000, 12_000_000]) {
      const data = T.content(n);
      const before = log.messages.length;
      ws.send(data);
      while (log.messages.length === before) await T.sleep(5);
      const back = new Uint8Array(log.messages.at(-1));
      sums.push({ n, same: (await T.sha256(back)) === (await T.sha256(data)) });
    }
    const t = "x".repeat(3_000_000);
    ws.send(t);
    while (log.messages.length < 4) await T.sleep(5);
    sums.push({ text: 3_000_000, same: log.messages.at(-1) === t });
    const base = log.messages.length;
    for (let i = 0; i < 3000; i += 1) ws.send(`m${i}`);
    while (log.messages.length < base + 3000) await T.sleep(5);
    const ordered = log.messages.slice(base).every((m, i) => m === `m${i}`);
    ws.close();
    await log.closed;
    return { sums, many: { count: 3000, ordered } };
  },
  /** `bufferedAmount` rising and falling. */
  buffered: async () => {
    const { ws, log } = T.ws();
    await log.opened;
    const chunk = T.content(1_000_000);
    const samples = [];
    for (let i = 0; i < 20; i += 1) ws.send(chunk);
    const first = ws.bufferedAmount;
    const t0 = performance.now();
    let peak = first;
    while (ws.bufferedAmount > 0) {
      peak = Math.max(peak, ws.bufferedAmount);
      samples.push(ws.bufferedAmount);
      await T.sleep(2);
    }
    const drained = performance.now() - t0;
    const returned = () => log.messages.reduce((n, m) => n + m.byteLength, 0);
    while (returned() < 20_000_000) await T.sleep(5);
    ws.close();
    await log.closed;
    return {
      rightAfterSending: first,
      peak,
      falling: samples.length > 3 && samples[0] > samples.at(-1),
      drainedMs: Math.round(drained),
      final: ws.bufferedAmount,
    };
  },
  /** Close from each end. */
  closes: async () => {
    const out = {};
    let a = T.ws();
    await a.log.opened;
    a.ws.close(4001, "page says bye");
    await a.log.closed;
    out.fromPage = a.log.close;
    a = T.ws();
    await a.log.opened;
    a.ws.send("close:4002:app says bye");
    await a.log.closed;
    out.fromApp = a.log.close;
    a = T.ws();
    await a.log.opened;
    a.ws.send("close:1000:");
    await a.log.closed;
    out.fromAppNormal = a.log.close;
    return out;
  },
  /** An upgrade that the app refuses. */
  refused: async () => {
    const { log } = T.ws("/refuse");
    await log.closed;
    return {
      events: log.events.join(),
      close: log.close,
      encryptionAtOpen: log.encryptionAtOpen ?? null,
    };
  },
  /** The session ends under an open WebSocket: what its `error` event holds. */
  sessionEnds: async () => {
    const { ws, log } = T.ws();
    await log.opened;
    ws.send("hi");
    await T.sleep(100);
    window.__open = log;
    return "armed";
  },
  /** Closing before open. */
  closeBeforeOpen: async () => {
    const { ws, log } = T.ws();
    ws.close();
    await log.closed;
    return { events: log.events.join(), close: log.close };
  },
};

async function run(mode, s) {
  const tab = await s.tab(mode, { person: "alice", shared: mode === "shared" });
  const out = {};
  for (const [name, f] of Object.entries(cases)) {
    out[name] = await tab.evaluate(f).catch((e) => `FAILED ${e.message}`);
  }
  return { tab, out };
}

const s = await setup();
const results = {};
try {
  for (const mode of ["plain", "shared"]) {
    const { tab, out } = await run(mode, s);
    results[mode] = out;
    s.deployment.terminateSessions();
    await sleep(800);
    out.sessionEnds = await tab.evaluate(() => ({
      events: window.__open.events.join(),
      close: window.__open.close,
    }));
    await tab.close();
    await sleep(500);
    s.deployment.endSessions?.();
  }
  for (const name of Object.keys(cases)) {
    const a = JSON.stringify(results.plain[name]);
    const b = JSON.stringify(results.shared[name]);
    report(`${name}: ${a === b ? "SAME in both" : "DIFFERENT"}`, {
      plain: results.plain[name],
      shared: results.shared[name],
    });
  }
} catch (e) {
  console.log("FAILED", e);
}
console.log(s.logs);
await s.stop();
process.exit(0);
