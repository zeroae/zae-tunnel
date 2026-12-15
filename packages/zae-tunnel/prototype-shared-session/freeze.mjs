// PROTOTYPE (throwaway): the tab that holds the session, frozen or discarded, with another in
// front. A plain Chromium driven over the DevTools protocol by hand (chrome.mjs), since
// Playwright keeps every page visible. See README.md, "A frozen or discarded tab".
//
//   node freeze.mjs                     every case, about 6 minutes
//   CASES=leader-freeze WATCH=180 node freeze.mjs
//   HEADED=1 xvfb-run -a node freeze.mjs
//   ENDING=1 node freeze.mjs            with the leader's session ended on `pagehide` (end.mjs)
//   CLOSE=1 CASES=leader-freeze node freeze.mjs   the frozen tab is closed, not brought back
import { fileURLToPath } from "node:url";
import { launch } from "./chrome.mjs";
import { startOrigin, startSetting } from "./setting.mjs";

const { deployment, app } = await startSetting();
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const keep = setInterval(() => {}, 1000);
const WATCH = Number(process.env.WATCH ?? 60);
const extension = fileURLToPath(new URL("./extension", import.meta.url));
const cases = process.env.CASES?.split(",") ?? ["leader-freeze", "leader-discard", "shared-freeze", "shared-discard"];

for (const name of cases) {
  const [holder, action] = name.split("-");
  const o = await startOrigin(deployment, name, { holder, locks: true, end: process.env.ENDING ? { how: process.env.ENDING === "1" ? "close" : process.env.ENDING } : null });
  const url = (role) => `${o.url}${o.scope}?scenario=lifecycle&role=${role}`;
  const c = await launch("about:blank", { headless: !process.env.HEADED, args: [`--load-extension=${extension}`, `--disable-extensions-except=${extension}`, ...(process.env.ARGS?.split(" ") ?? [])] });
  const count = (event, role) => o.log.filter((e) => e.event === event && e.role === role).length;
  const until = async (is, what) => {
    for (let i = 0; i < 300; i += 1) {
      if (is()) return;
      await sleep(50);
    }
    throw new Error(`no ${what}`);
  };
  try {
    const first = await c.attach((t) => t.type === "page");
    await first.send("Page.navigate", { url: url("back") });
    await until(() => count("alive", "back") > 1, "first tab");
    // A new tab in the same window, which hides the first.
    await c.send("Target.createTarget", { url: url("front") });
    await until(() => count("answer", "front") > 5, "answers in the front tab");
    const last = (role) => o.log.findLast((e) => e.event === "alive" && e.role === role);
    console.log(`\n=== ${holder === "leader" ? "the LEADER TAB" : "the SharedWorker's other tab"}, ${action === "freeze" ? "FROZEN (Page.setWebLifecycleState)" : "DISCARDED (chrome.tabs.discard)"}`);
    console.log("before:", JSON.stringify({ back: { visibility: last("back").visibility, leader: last("back").leader }, front: { visibility: last("front").visibility, leader: last("front").leader, ticks: last("front").ticks } }));
    const sessions = o.sessions.size;
    const at = Date.now();
    let worker;
    let tabId;
    if (action === "freeze") {
      const back = await c.attach((t) => t.type === "page" && t.url.includes("role=back"));
      await back.send("Page.setWebLifecycleState", { state: "frozen" });
      worker = back;
    } else {
      // The extension's worker, among any the browser has of its own.
      for (let i = 0; i < 40 && !worker; i += 1) {
        for (const t of (await c.targets()).filter((t) => t.type === "service_worker" && t.url.startsWith("chrome-extension://") && t.url.endsWith("/background.js"))) {
          const it = await c.attach((x) => x.targetId === t.targetId);
          if ((await it.evaluate("chrome.runtime.getManifest().name")).startsWith("PROTOTYPE")) worker = it;
        }
        await sleep(100);
      }
      tabId = await worker.evaluate(`chrome.tabs.query({}).then((tabs) => tabs.find((t) => t.url.includes("role=back")).id)`);
      console.log("discard answered:", JSON.stringify(await worker.evaluate(`chrome.tabs.discard(${tabId}).then((t) => t ? { discarded: t.discarded, status: t.status } : "nothing")`)));
      await sleep(500);
      console.log("page targets left:", (await c.targets()).filter((t) => t.type === "page" && t.url.includes("role=")).map((t) => t.url.split("role=")[1]).join(", "));
    }
    await sleep(WATCH * 1000);
    const report = (from, to) => {
      const inIt = (e) => e.at >= from && e.at < to;
      const answers = o.log.filter((e) => e.event === "answer" && e.sentAt >= from && e.sentAt < to);
      const back = o.log.filter((e) => e.event === "alive" && e.role === "back" && inIt(e));
      const front = o.log.filter((e) => e.event === "alive" && e.role === "front" && inIt(e));
      const firstAnswer = o.log.find((e) => e.event === "answer" && e.sentAt >= from && !e.error);
      return {
        backTabReports: back.length,
        backEvents: o.log.filter((e) => ["freeze", "resume", "lifecycle-ready"].includes(e.event) && e.role === "back" && inIt(e)).map((e) => `${e.event}${e.wasDiscarded ? " wasDiscarded" : ""} at ${((e.at - at) / 1000).toFixed(1)}s`),
        frontLeads: front.at(-1)?.leader,
        frontTicks: front.length ? `${front[0].ticks} -> ${front.at(-1).ticks}` : "no report",
        frontStreamErrors: front.at(-1)?.errors,
        frontReadyState: front.at(-1)?.readyState,
        requestsSent: front.length,
        answered: answers.filter((e) => !e.error).length,
        failed: answers.filter((e) => e.error).length,
        slowestAnswerMs: answers.length ? Math.max(...answers.map((e) => e.ms)) : null,
        firstAnswerOfARequestSentSince: firstAnswer ? `sent at ${((firstAnswer.sentAt - at) / 1000).toFixed(1)}s, answered at ${((firstAnswer.at - at) / 1000).toFixed(1)}s` : "none",
        ...(answers.some((e) => e.error) ? { failures: [...new Set(answers.filter((e) => e.error).map((e) => e.error))], failedBetweenS: [Math.min, Math.max].map((f) => Math.round((f(...answers.filter((e) => e.error).map((e) => e.at)) - at) / 1000)) } : {}),
        serviceWorkerStarts: o.swStarts,
        serviceWorkersStopped: o.log.filter((e) => e.from === "sw" && e.event === "socket-closed" && inIt(e)).map((e) => `${Math.round((e.at - at) / 1000)}s`),
        newSessions: o.sessions.size - sessions,
        sessionsLive: o.live().length,
      };
    };
    const during = Date.now();
    console.log(`the ${WATCH} s after:`, JSON.stringify(report(at, during)));
    console.log("the holder said it was ending:", o.log.filter((e) => e.event === "end").length);
    // Brought back: resumed, or selected again, which loads a discarded tab anew.
    if (process.env.CLOSE) await c.send("Target.closeTarget", { targetId: worker.targetId });
    else if (action === "freeze") await worker.send("Page.setWebLifecycleState", { state: "active" });
    else await worker.evaluate(`chrome.tabs.update(${tabId}, { active: true }).then(() => true)`);
    await sleep(Number(process.env.AFTER ?? 15) * 1000);
    const answered = o.log.filter((e) => e.event === "answer" && e.sentAt < during && e.at >= during);
    console.log("the holder said it was ending, by now:", o.log.filter((e) => e.event === "end").length, "; the agent heard a goodbye:", [...o.sessions].filter((id) => deployment.ended.includes(id)).length, "; the broker was asked to terminate:", deployment.asked["/terminate"].length, "; Client.close returned:", o.log.filter((e) => e.event === "end-closed").length);
    console.log(`${process.env.AFTER ?? 15} s after it was ${process.env.CLOSE ? "closed" : "brought back"}:`, JSON.stringify({ ...report(during, Date.now()), heldRequestsAnsweredNow: answered.filter((e) => !e.error).length, heldRequestsFailedNow: answered.filter((e) => e.error).length }));
  } catch (error) {
    console.log(name, "FAILED:", error.message);
    if (process.env.DEBUG) console.log(o.log.filter((e) => e.from !== "sw" || e.event !== "sw-answered").slice(0, 60).map((e) => `${e.from}:${e.event} ${e.role ?? ""} ${e.visibility ?? ""} ${e.error ?? ""} ${e.message ?? ""}`).join("\n"), o.missed, (await c.targets()).map((t) => `${t.type} ${t.url.slice(0, 90)}`));
  }
  await c.stop();
  o.stop();
}
clearInterval(keep);
app.stop();
await deployment.stop();
process.exit(0);
