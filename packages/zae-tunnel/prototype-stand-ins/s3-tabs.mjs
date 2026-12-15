// PROTOTYPE (#472). Question 3: two tabs, one session for one person.
import { report, setup, sleep } from "./lib.mjs";

const REPEAT = Number(process.env.REPEAT ?? 10);
const echo = (tab) =>
  tab.evaluate(async () => {
    const { ws, log } = T.ws();
    await log.opened;
    ws.send("ping");
    while (log.messages.length < 1) await T.sleep(5);
    const got = log.messages[0];
    window.__ws = { ws, log };
    return got;
  });
const s = await setup();
const out = {};
try {
  // 1. One person, two tabs: one session. REPEAT times, the two tabs' first calls at once.
  const same = [];
  for (let i = 0; i < REPEAT; i += 1) {
    const before = s.deployment.asked["/sessions"].length;
    const [a, b] = await Promise.all([
      s.tab(`a${i}`, { person: `alice${i}`, start: { tunnel: `t${i}` } }),
      s.tab(`b${i}`, { person: `alice${i}`, start: { tunnel: `t${i}` } }),
    ]);
    await Promise.all([echo(a), echo(b)]);
    await Promise.all([
      a.evaluate(() => T.name(() => T.svc.fetch("/small"))),
      b.evaluate(() => T.name(() => T.svc.fetch("/small"))),
    ]);
    same.push(s.deployment.asked["/sessions"].length - before);
    await Promise.all([a.close(), b.close()]);
  }
  out.onePersonTwoTabsSessionsStarted = {
    runs: REPEAT,
    counts: same,
    allOne: same.every((n) => n === 1),
  };
  // And today's clients, one in each tab (the control).
  const control = [];
  for (let i = 0; i < REPEAT; i += 1) {
    const before = s.deployment.asked["/sessions"].length;
    const [a, b] = await Promise.all([
      s.tab(`pa${i}`, {
        person: `carol${i}`,
        shared: false,
        start: { tunnel: `p${i}` },
      }),
      s.tab(`pb${i}`, {
        person: `carol${i}`,
        shared: false,
        start: { tunnel: `p${i}` },
      }),
    ]);
    await Promise.all([
      a.evaluate(() => T.name(() => T.svc.fetch("/small"))),
      b.evaluate(() => T.name(() => T.svc.fetch("/small"))),
    ]);
    control.push(s.deployment.asked["/sessions"].length - before);
    await Promise.all([a.close(), b.close()]);
  }
  out.controlSessionsStarted = { counts: control };

  // 2. Two people: two sessions. 3. One tab closes: the other's WebSocket goes on. 4. A tab that never turns it on.
  const t0 = s.deployment.asked["/sessions"].length;
  const a = await s.tab("alice-1", {
    person: "alice",
    start: { tunnel: "home" },
  });
  const a2 = await s.tab("alice-2", {
    person: "alice",
    start: { tunnel: "home" },
  });
  const b = await s.tab("bob", { person: "bob", start: { tunnel: "home" } });
  const got = await Promise.all([echo(a), echo(a2), echo(b)]);
  const first = t0 + 1;
  const liveNow = () =>
    s.deployment.live().filter((id) => Number(id.split("-")[1]) >= first)
      .length;
  out.twoPeopleThreeTabs = {
    echoes: got,
    sessionsStarted: s.deployment.asked["/sessions"].length - t0,
    live: liveNow(),
  };
  const plain = await s.tab("plain", {
    person: "alice",
    shared: false,
    start: { tunnel: "home" },
  });
  await echo(plain);
  out.plainTabBesideThem = {
    sessionsStarted: s.deployment.asked["/sessions"].length - t0,
    live: liveNow(),
  };
  await a.close();
  await sleep(1500);
  out.afterTab1Closes = {
    tab2WebSocket: await a2.evaluate(async () => {
      window.__ws.ws.send("still there?");
      while (window.__ws.log.messages.length < 2) await T.sleep(5);
      return {
        reply: window.__ws.log.messages[1],
        readyState: window.__ws.ws.readyState,
      };
    }),
    tab2NewFetch: await a2.evaluate(() => T.name(() => T.svc.fetch("/small"))),
    live: liveNow(),
    sessionsStarted: s.deployment.asked["/sessions"].length - t0,
    workerTabsAlive: (await a2.evaluate(() => T.link.dump())).tabs
      .filter((t) => t.alive)
      .map((t) => `${t.person}:${t.streams}`),
  };
  for (const [k, v] of Object.entries(out)) report(k, { result: v });
} catch (e) {
  console.log("FAILED", e);
}
console.log(s.logs);
await s.stop();
process.exit(0);
