// PROTOTYPE (#472). Question 4: the last token used to end the session after the last tab has gone
// and the 30-second wait is over. One origin (so one SharedWorker) for each run, all at once.
import { report, setup, sleep, tap } from "./lib.mjs";
import { startOrigin } from "./setting.mjs";

const N = Number(process.env.RUNS ?? 10);
const s = await setup();
const out = {};
const sessionOf = (person) => {
  const i = tap
    .filter((e) => e.path === "/sessions" && e.auth)
    .findIndex((e) => e.auth?.endsWith(`.${person}`));
  return i < 0 ? undefined : `session-${i + 1}`;
};
async function tabOn(origin, person, { ttl = 3600_000, tunnel = "home" } = {}) {
  const page = await s.context.newPage();
  await page.goto(`${origin.url}/`);
  await page.waitForFunction(() => window.T);
  await page.evaluate((o) => T.start(o), {
    broker: s.deployment.url,
    person,
    tunnel,
    ttl,
  });
  return page;
}
try {
  const groups = [
    ["ends", N, 3600_000],
    ["tokenRunsOut", 3, 20_000],
    ["returns", N, 3600_000],
  ];
  const runs = [];
  for (const [kind, count, ttl] of groups) {
    for (let i = 0; i < count; i += 1) {
      const origin = await startOrigin(s.deployment, {});
      const person = `${kind}${i}`;
      const page = await tabOn(origin, person, { ttl });
      await page.evaluate(async () => {
        const r = await T.svc.fetch("/small");
        await r.text();
        const { ws, log } = T.ws();
        await log.opened;
        ws.send("hi");
        await T.sleep(100);
      });
      runs.push({ kind, i, origin, page, person, ttl });
    }
  }
  const lastMinted = new Map();
  for (const r of runs)
    lastMinted.set(
      r.person,
      await r.page.evaluate(() => T.tokens.at(-1).token),
    );
  // Everybody's only tab closes now.
  const closedAt = Date.now();
  await Promise.all(runs.map((r) => r.page.close()));
  const seen = new Map();
  // The `returns` runs open a new tab 5 s later, and close it again at once.
  await sleep(5000);
  for (const r of runs.filter((r) => r.kind === "returns")) {
    r.again = await tabOn(r.origin, r.person);
    r.found = await r.again.evaluate(() =>
      T.name(async () => await (await T.svc.fetch("/small")).text()),
    );
  }
  const startsAfterReturn = s.deployment.asked["/sessions"].length;
  const returnedAt = Date.now();
  for (let t = 0; t < 120_000; t += 100) {
    for (const r of runs) {
      const id = sessionOf(r.person);
      if (id && s.deployment.over.has(id) && !seen.has(id))
        seen.set(id, Date.now());
    }
    if (
      seen.size >= N + 0 &&
      runs
        .filter((r) => r.kind === "ends")
        .every((r) => seen.has(sessionOf(r.person)))
    ) {
      if (Date.now() - closedAt > 33_000) break;
    }
    if (Date.now() - closedAt > 38_000) break;
    await sleep(100);
  }
  const rows = (kind) =>
    runs
      .filter((r) => r.kind === kind)
      .map((r) => {
        const id = sessionOf(r.person);
        const term = tap
          .filter(
            (e) => e.path === "/terminate" && e.auth?.endsWith(`.${r.person}`),
          )
          .at(-1);
        return {
          endedAfterS: seen.has(id)
            ? +((seen.get(id) - closedAt) / 1000).toFixed(1)
            : null,
          terminateWithTheLastToken: term
            ? term.auth === `Bearer ${lastMinted.get(r.person)}`
            : null,
          startedSessions: tap.filter(
            (e) => e.path === "/sessions" && e.auth?.endsWith(`.${r.person}`),
          ).length,
        };
      });
  const ends = rows("ends");
  out.lastTabGone_waits30s = {
    runs: N,
    ended: ends.filter((x) => x.endedAfterS !== null).length,
    afterS: ends.map((x) => x.endedAfterS),
    terminateUsedLastToken: ends.filter((x) => x.terminateWithTheLastToken)
      .length,
  };
  out.lastTokenRunsOut_20sTokens = rows("tokenRunsOut");
  const ret = rows("returns");
  out.newTabAt5s_foundIt = {
    runs: N,
    answered: runs.filter((r) => r.kind === "returns" && r.found === "ok")
      .length,
    sessionsStartedEach: ret.map((x) => x.startedSessions),
    endedBy38s: ret.filter((x) => x.endedAfterS !== null).length,
  };
  for (const [k, v] of Object.entries(out)) report(k, { result: v });
  // Return: close the returned tabs, and see them end 30 s later.
  const second = Date.now();
  await Promise.all(runs.filter((r) => r.again).map((r) => r.again.close()));
  const endAgain = new Map();
  for (let t = 0; t < 40_000; t += 100) {
    for (const r of runs.filter((r) => r.kind === "returns")) {
      const id = sessionOf(r.person);
      if (id && s.deployment.over.has(id) && !endAgain.has(id))
        endAgain.set(id, Date.now());
    }
    if (endAgain.size === N) break;
    await sleep(100);
  }
  report("returnedTabs_closeAgain", {
    endedAfterS: [...endAgain.values()].map(
      (v) => +((v - second) / 1000).toFixed(1),
    ),
  });
  report("sessionsLeftLive", { live: s.deployment.live().length });
} catch (e) {
  console.log("FAILED", e);
}
console.log(s.logs);
await s.stop();
process.exit(0);
