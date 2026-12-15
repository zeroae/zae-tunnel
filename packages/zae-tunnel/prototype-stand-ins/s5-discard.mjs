// PROTOTYPE (#472). Question 5, part 2: a tab that the browser discarded, or froze, while the
// person signed out in another tab. A plain Chromium on the debugging port (chrome.mjs), with an
// extension to force `chrome.tabs.discard`, as the earlier prototype's freeze.mjs did.
import { fileURLToPath } from "node:url";
import { launch } from "./chrome.mjs";
import { startOrigin, startSetting, tap } from "./setting.mjs";

const { deployment, app } = await startSetting();
const origin = await startOrigin(deployment);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const extension = fileURLToPath(new URL("./extension", import.meta.url));
const c = await launch("about:blank", {
  headless: true,
  args: [
    `--load-extension=${extension}`,
    `--disable-extensions-except=${extension}`,
  ],
});
const out = {};
const url = (name, person, more = "") =>
  `${origin.url}/?broker=${encodeURIComponent(deployment.url)}&person=${person}&name=${name}${more}`;
const J = (e) => `JSON.stringify(${e})`;
const evalIn = async (t, e) => JSON.parse(await t.evaluate(J(e)));
async function open(name, person) {
  await c.send("Target.createTarget", { url: url(name, person) });
  const t = await c.attach(
    (x) => x.type === "page" && x.url.includes(`name=${name}`),
  );
  for (
    let i = 0;
    i < 100 && !(await t.evaluate("Boolean(window.T && T.boot)"));
    i += 1
  )
    await sleep(50);
  await t.evaluate("T.boot.started");
  return t;
}
const ext = async () => {
  for (let i = 0; i < 60; i += 1) {
    for (const t of (await c.targets()).filter(
      (t) =>
        t.type === "service_worker" &&
        t.url.startsWith("chrome-extension://") &&
        t.url.endsWith("/background.js"),
    )) {
      const it = await c.attach((x) => x.targetId === t.targetId);
      if (
        (await it.evaluate("chrome.runtime.getManifest().name"))?.startsWith(
          "PROTOTYPE",
        )
      )
        return it;
    }
    await sleep(100);
  }
  throw new Error("no extension worker");
};
const tabId = (w, name) =>
  w.evaluate(
    `chrome.tabs.query({}).then((tabs) => tabs.find((t) => t.url.includes("name=${name}")).id)`,
  );
const work = async (t) =>
  t.evaluate(
    `T.name(async () => (await (await T.svc.fetch("/small")).text()))`,
  );
try {
  const w = await ext();
  // A. discarded, the person signs out in another tab, the discarded one is opened again
  const d = await open("D", "alice-d");
  await d.evaluate(
    `T.name(async () => (await (await T.svc.fetch("/small")).text()))`,
  );
  const before = await evalIn(
    d,
    "({ record: T.signIn.record(T.broker), boot: { ...T.boot, started: undefined } })",
  );
  const f = await open("F", "alice-d");
  const idD = await tabId(w, "D");
  const discarded = await w.evaluate(
    `chrome.tabs.discard(${idD}).then((t) => t ? { discarded: t.discarded } : "nothing")`,
  );
  await sleep(500);
  const targetsLeft = (await c.targets()).filter(
    (t) => t.type === "page" && t.url.includes("name=D"),
  ).length;
  const t0 = Date.now();
  await f.evaluate("T.signOut()");
  await sleep(1500);
  const endedAfterSignOut = deployment.over.size;
  await w.evaluate(
    `chrome.tabs.update(${idD}, { active: true }).then(() => true)`,
  );
  const d2 = await c.attach(
    (x) => x.type === "page" && x.url.includes("name=D"),
  );
  for (
    let i = 0;
    i < 100 && !(await d2.evaluate("Boolean(window.T && T.boot)"));
    i += 1
  )
    await sleep(50);
  const after = await evalIn(
    d2,
    "({ boot: { ...T.boot, started: undefined }, record: T.signIn.record(T.broker), signedOutCalls: T.signedOutCalls, svc: Boolean(T.svc) })",
  );
  out.A_discardedThenSignedOutElsewhere = {
    before,
    discarded,
    pageTargetsAfterDiscard: targetsLeft,
    sessionsOverAfterSignOut: endedAfterSignOut,
    after,
  };

  // B. control: discarded and opened again, nobody signed out
  const d3 = await open("D3", "bob-d");
  await d3.evaluate(
    `T.name(async () => (await (await T.svc.fetch("/small")).text()))`,
  );
  const f3 = await open("F3", "bob-d");
  const id3 = await tabId(w, "D3");
  await w.evaluate(
    `chrome.tabs.discard(${id3}).then((t) => t ? { discarded: t.discarded } : "nothing")`,
  );
  await sleep(500);
  await w.evaluate(
    `chrome.tabs.update(${id3}, { active: true }).then(() => true)`,
  );
  const d4 = await c.attach(
    (x) => x.type === "page" && x.url.includes("name=D3"),
  );
  for (
    let i = 0;
    i < 100 && !(await d4.evaluate("Boolean(window.T && T.boot)"));
    i += 1
  )
    await sleep(50);
  await d4.evaluate("T.boot.started");
  out.B_discardedControlNoSignOut = {
    boot: await evalIn(d4, "({ ...T.boot, started: undefined })"),
    next: await work(d4),
  };

  // C. frozen while the person signs out elsewhere, then resumed
  const z = await open("Z", "carol-z");
  await z.evaluate(
    `T.name(async () => (await (await T.svc.fetch("/small")).text()))`,
  );
  const g = await open("G", "carol-z");
  await z.send("Page.setWebLifecycleState", { state: "frozen" });
  await sleep(300);
  await g.evaluate("T.signOut()");
  await sleep(1500);
  await z.send("Page.setWebLifecycleState", { state: "active" });
  await sleep(800);
  out.C_frozenThenResumed = await evalIn(
    z,
    "({ signedOutCalls: T.signedOutCalls, record: T.signIn.record(T.broker), storageEvent: T.boot.droppedByStorageEvent ?? null })",
  );
  out.C_frozenThenResumed.nextCall = await work(z);
  out.sessionsLive = deployment.live().length;
  for (const [k, v] of Object.entries(out))
    console.log(`\n## ${k}\n${JSON.stringify(v, null, 1)}`);
} catch (e) {
  console.log("FAILED", e);
}
await c.stop();
origin.stop();
app.stop();
await deployment.stop();
process.exit(0);
