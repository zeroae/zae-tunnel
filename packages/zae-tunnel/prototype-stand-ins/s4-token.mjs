// PROTOTYPE (#472). Question 4: the token asked across the port: a tab that does not answer,
// a slow one, one that throws; and that no message to a page carries a token.
import { report, setup, sleep, tap } from "./lib.mjs";

const s = await setup();
const out = {};
const worker = async (tab) => (await tab.evaluate(() => T.link.dump())).trace;
const fromSince = async (tab, n) =>
  (await worker(tab))
    .slice(n)
    .filter((e) => e.event === "token")
    .map((e) => e.from + (e.other ? `(${e.other})` : ""));
const open = (tab, tunnel) =>
  tab.evaluate(
    (t) =>
      T.name(async () => {
        const r = await T.serviceFor(t).fetch("/small");
        await r.text();
      }),
    tunnel,
  );
try {
  // ---- a tab that does not answer, with its last token valid
  const a = await s.tab("a", { person: "alice", start: { ttl: 3600_000 } });
  await open(a, "t1");
  let n = (await worker(a)).length;
  await a.evaluate(() => (T.mode = { kind: "never" }));
  let t = Date.now();
  out.silentTabLastTokenValid = {
    result: await open(a, "t2"),
    ms: Date.now() - t,
    tokenFrom: await fromSince(a, n),
  };
  // ---- slow, throws
  n = (await worker(a)).length;
  await a.evaluate(() => (T.mode = { kind: "slow", ms: 600 }));
  t = Date.now();
  out.slowTab600ms = {
    result: await open(a, "t3"),
    ms: Date.now() - t,
    tokenFrom: await fromSince(a, n),
  };
  n = (await worker(a)).length;
  await a.evaluate(() => (T.mode = { kind: "slow", ms: 4000 }));
  t = Date.now();
  out.slowTab4000ms_lastTokenValid = {
    result: await open(a, "t4"),
    ms: Date.now() - t,
    tokenFrom: await fromSince(a, n),
  };
  n = (await worker(a)).length;
  await a.evaluate(() => (T.mode = { kind: "throw" }));
  out.tabThrows = {
    result: await open(a, "t5"),
    tokenFrom: await fromSince(a, n),
  };
  await a.close();
  await sleep(300);

  // ---- last token not valid (it runs out in 1 s): no other tab, then another tab of the person, then another person's tab
  for (const [label, others] of [
    ["none", []],
    ["same", ["alice"]],
    ["other", ["bob"]],
  ]) {
    const x = await s.tab(`x-${label}`, {
      person: "alice",
      start: { ttl: 1000, tunnel: "u" },
    });
    await open(x, `u-${label}-warm`.toLowerCase());
    const extra = [];
    for (const p of others)
      extra.push(
        await s.tab(`y-${label}-${p}`, {
          person: p,
          start: { ttl: 3600_000, tunnel: "u" },
        }),
      );
    for (const y of extra)
      await y.evaluate(() => T.name(() => T.svc.fetch("/small")));
    await x.evaluate(() => (T.mode = { kind: "never" }));
    n = (await worker(x)).length;
    t = Date.now();
    const result = await open(x, `u-${label}`);
    out[`silentTabLastTokenRunOut_${label}`] = {
      result,
      ms: Date.now() - t,
      tokenFrom: await fromSince(x, n),
    };
    for (const p of [x, ...extra]) await p.close();
    await sleep(300);
  }

  // ---- no message to a page carries a token
  const p1 = await s.tab("search-1", {
    person: "alice",
    start: { tunnel: "q" },
  });
  const p2 = await s.tab("search-2", {
    person: "alice",
    start: { tunnel: "q" },
  });
  for (const p of [p1, p2]) {
    await p.evaluate(async () => {
      const { ws, log } = T.ws();
      await log.opened;
      ws.send("x");
      await T.sleep(200);
      ws.close();
      await T.svc.fetch("/small").then((r) => r.text());
      await T.svc.fetch("/source/300000").then((r) => r.arrayBuffer());
    });
  }
  const searched = [];
  const messages = 0;
  for (const p of [p1, p2]) {
    searched.push(
      await p.evaluate(async () => {
        const dump = await new Promise((resolve) => {
          const q = 7777;
          const old = T.link.port.onmessage;
          T.link.port.onmessage = (e) =>
            e.data.t === "dump-sent" ? resolve(e.data) : old(e);
          T.link.port.postMessage({ t: "dump-sent", q });
        });
        const hay = [...T.link.received, ...dump.sent].join("\n");
        const needles = T.tokens.flatMap((x) => [x.token, x.jti, x.claims]);
        return {
          messagesSeenByPage: T.link.received.length,
          messagesWorkerSent: dump.sent.length,
          tokensMinted: T.tokens.length,
          needleHits: needles.filter((n) => hay.includes(n)).length,
          anyJwtShape: /e30\.[A-Za-z0-9_-]+\.[a-z]/.test(hay),
          anyAuthorizationWord: /bearer|authorization/i.test(hay),
        };
      }),
    );
  }
  out.noTokenInMessagesToPages = searched;
  // The tokens that the broker did get, for the record.
  out.brokerCallsSeen = tap.length;
  for (const [k, v] of Object.entries(out)) report(k, { result: v });
} catch (e) {
  console.log("FAILED", e);
}
console.log(s.logs);
await s.stop();
process.exit(0);
