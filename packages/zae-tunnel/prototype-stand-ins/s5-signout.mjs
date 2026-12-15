// PROTOTYPE (#472). Question 5, part 1: a sign-out in one tab reaches the other tabs of the person.
import { report, setup, sleep, tap } from "./lib.mjs";

const s = await setup();
const out = {};
const live = () => s.deployment.live().length;
const idOf = (person) => {
  const i = tap
    .filter((e) => e.path === "/sessions" && e.auth)
    .findIndex((e) => e.auth.endsWith(`.${person}`));
  return `session-${i + 1}`;
};
const prepare = async (tab) =>
  tab.evaluate(async () => {
    const { ws, log } = T.ws();
    await log.opened;
    window.__ws = { ws, log };
    const response = await T.svc.fetch("/endless");
    window.__body = {
      reader: response.body.getReader(),
      state: "reading",
      got: 0,
    };
    (async () => {
      try {
        for (;;) {
          const { done, value } = await window.__body.reader.read();
          if (done) return (window.__body.state = "ended");
          window.__body.got += value.length;
        }
      } catch (e) {
        window.__body.state = `error ${e.name}`;
      }
    })();
    await T.sleep(200);
  });
try {
  const runs = [];
  for (let i = 0; i < Number(process.env.RUNS ?? 10); i += 1) {
    const [p1, p2, p3] = [`alice${i}`, `alice${i}`, `bob${i}`];
    const tab1 = await s.tab(`t1-${i}`, {
      person: p1,
      start: { tunnel: `s${i}` },
    });
    const tab2 = await s.tab(`t2-${i}`, {
      person: p2,
      start: { tunnel: `s${i}` },
    });
    const tab3 = await s.tab(`t3-${i}`, {
      person: p3,
      start: { tunnel: `s${i}` },
    });
    for (const t of [tab1, tab2, tab3]) await prepare(t);
    const sessionsAlice = idOf(p1);
    const sessionsBob = idOf(p3);
    const liveBefore = [
      s.deployment.over.has(sessionsAlice),
      s.deployment.over.has(sessionsBob),
    ];
    const t0 = Date.now();
    await tab1.evaluate(() => T.signOut());
    // The session ends at once.
    let endedAfter = null;
    for (let k = 0; k < 100 && endedAfter === null; k += 1) {
      if (s.deployment.over.has(sessionsAlice)) endedAfter = Date.now() - t0;
      else await sleep(20);
    }
    await sleep(500);
    const r = {
      aliceSessionEndedAfterMs: endedAfter,
      bobSessionOver: s.deployment.over.has(sessionsBob),
      tab2NextCall: await tab2.evaluate(() =>
        T.name(() => T.svc.fetch("/small")),
      ),
      tab2NewWebSocket: await tab2.evaluate(async () => {
        const { log } = T.ws();
        await log.closed;
        return log.events.join();
      }),
      tab2OnSignedOut: await tab2.evaluate(() => T.signedOutCalls),
      tab1OnSignedOut: await tab1.evaluate(() => T.signedOutCalls),
      tab2WebSocketReadyState: await tab2.evaluate(
        () => window.__ws.ws.readyState,
      ),
      tab2StreamEnded: await tab2.evaluate(() => window.__body.state),
      tab1StreamEnded: await tab1.evaluate(() => window.__body.state),
      tab3BodyStillReading: await tab3.evaluate(() => window.__body.state),
      tab3WebSocketEchoes: await tab3.evaluate(async () => {
        window.__ws.ws.send("still");
        const n = window.__ws.log.messages.length;
        for (
          let k = 0;
          k < 100 && window.__ws.log.messages.length === n;
          k += 1
        )
          await T.sleep(20);
        return window.__ws.log.messages.at(-1) === "still";
      }),
      tab3NewFetch: await tab3.evaluate(() =>
        T.name(() => T.svc.fetch("/small")),
      ),
      tab2SessionStorageRecord: await tab2.evaluate(() =>
        T.signIn.record(T.broker),
      ),
      tab2StorageEventNote: await tab2.evaluate(
        () => localStorage.getItem(T.signIn.note(T.broker)) !== null,
      ),
    };
    r.liveBefore = liveBefore;
    runs.push(r);
    for (const t of [tab1, tab2, tab3]) await t.close();
  }
  const count = (f) => runs.filter(f).length;
  out.runs = runs.length;
  out.aliceSessionEndedAtOnce = {
    count: count(
      (r) =>
        r.aliceSessionEndedAfterMs !== null &&
        r.aliceSessionEndedAfterMs < 1500,
    ),
    msList: runs.map((r) => r.aliceSessionEndedAfterMs),
  };
  out.bobSessionKept = count((r) => !r.bobSessionOver);
  out.tab2SignInNeeded_nextCall = count((r) =>
    r.tab2NextCall.startsWith("sign-in needed"),
  );
  out.tab2NextCallExamples = [...new Set(runs.map((r) => r.tab2NextCall))];
  out.tab2NewWebSocketEvents = [
    ...new Set(runs.map((r) => r.tab2NewWebSocket)),
  ];
  out.tab2OnSignedOutCalledOnce = count((r) => r.tab2OnSignedOut === 1);
  out.tab1OnSignedOutNotCalled = count((r) => r.tab1OnSignedOut === 0);
  out.tab2WebSocketClosed = count((r) => r.tab2WebSocketReadyState === 3);
  out.tab2StreamEndedStates = [...new Set(runs.map((r) => r.tab2StreamEnded))];
  out.tab1StreamEndedStates = [...new Set(runs.map((r) => r.tab1StreamEnded))];
  out.tab3KeptGoing = count(
    (r) =>
      r.tab3BodyStillReading === "reading" &&
      r.tab3WebSocketEchoes &&
      r.tab3NewFetch === "ok",
  );
  out.tab2SessionStorageStillHasSignIn = count(
    (r) => r.tab2SessionStorageRecord !== null,
  );
  for (const [k, v] of Object.entries(out)) report(k, { result: v });
} catch (e) {
  console.log("FAILED", e);
}
console.log(s.logs);
await s.stop();
process.exit(0);
