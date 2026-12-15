// PROTOTYPE (throwaway): what ends the session at the broker when its holder goes. See
// README.md, "Ending the session when its holder goes".
//
//   node end.mjs                          every variant, 20 times each, under Playwright
//   VARIANTS=l-none,l-close N=5 node end.mjs
//   DELAY=150 VARIANTS=... node end.mjs   the broker 150 ms away, each way
//   PLAIN=1 VARIANTS=... node end.mjs     plain Chromium, no debugging port: the tab is told
//                                         over the report socket to close or reload itself
import { spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { connect, createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { chromium } from "playwright-core";
import { startOrigin, startSetting } from "./setting.mjs";

const { deployment, app } = await startSetting();
// `DELAY=150`: the broker and the sessions' WebSockets are that many ms away, each way.
if (process.env.DELAY) {
  const to = Number(new URL(deployment.url).port);
  const late = (from, onto) => {
    from.on("data", (d) =>
      setTimeout(
        () => onto.writable && onto.write(d),
        Number(process.env.DELAY),
      ),
    );
    from.on("end", () =>
      setTimeout(() => onto.end(), Number(process.env.DELAY)),
    );
    from.on("error", () =>
      setTimeout(() => onto.destroy(), Number(process.env.DELAY)),
    );
  };
  const proxy = createServer((a) => {
    const b = connect(to, "127.0.0.1");
    late(a, b);
    late(b, a);
  });
  await new Promise((r) => proxy.listen(0, "127.0.0.1", r));
  deployment.url = `http://127.0.0.1:${proxy.address().port}`;
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const N = Number(process.env.N ?? 20);
const CONCURRENCY = Number(process.env.CONCURRENCY ?? 4);
const SETTLE = Number(process.env.SETTLE ?? 3000);

const shared = (end, extended = false) => ({ holder: "shared", end, extended });
const leader = (end) => ({ holder: "leader", end });
const VARIANTS = {
  "s-none": shared(null),
  "s-close": shared({ how: "close" }),
  "s-keepalive": shared({ how: "keepalive" }),
  "s-both": shared({ how: "close+keepalive" }),
  "s-returning": shared(
    { how: "close+keepalive", watch: "lock", grace: 5000, returning: true },
    true,
  ),
  "s-wait-30": shared(
    { how: "close+keepalive", watch: "lock", grace: 30000 },
    true,
  ),
  "s-ext-none": shared(null, true),
  "s-lock": shared({ how: "close+keepalive", watch: "lock" }),
  "s-ext-lock-0": shared({ how: "close+keepalive", watch: "lock" }, true),
  "s-ext": shared({ how: "close+keepalive", grace: 2000 }, true),
  "s-ext-lock": shared(
    { how: "close+keepalive", grace: 2000, watch: "lock" },
    true,
  ),
  "l-none": leader(null),
  "l-close": leader({ how: "close" }),
  "l-keepalive": leader({ how: "keepalive" }),
  "l-both": leader({ how: "close+keepalive" }),
  "l-beacon": leader({ how: "beacon" }),
  "l-socket": leader({ how: "socket" }),
  "l-unload": leader({ how: "close+keepalive", on: "beforeunload" }),
  "l-visibility": leader({ how: "close+keepalive", on: "visibilitychange" }),
};
// The same `keepalive` request, where the worker sends it itself, or has a static route for
// the broker so that it is never asked about it (unload.mjs).
for (const [from, holder] of [
  ["s-keepalive", "s"],
  ["l-keepalive", "l"],
]) {
  VARIANTS[`${holder}-keepalive-sends`] = {
    ...VARIANTS[from],
    sendTerminate: true,
  };
  VARIANTS[`${holder}-keepalive-routed`] = { ...VARIANTS[from], routed: true };
}
const names = process.env.VARIANTS?.split(",") ?? Object.keys(VARIANTS);
const scenarios = process.env.SCENARIOS?.split(",") ?? [
  "close",
  "reload",
  "close-of-two",
];

const browser = process.env.PLAIN ? undefined : await chromium.launch();
console.log(
  `Chromium ${browser?.version() ?? "(plain, --headless=new, no debugging port)"}; ${N} times each, counted ${SETTLE} ms after`,
);

const waitFor = async (what, is, ms = 15_000) => {
  const until = Date.now() + ms;
  while (!is()) {
    if (Date.now() > until) throw new Error(`no ${what} in ${ms} ms`);
    await sleep(20);
  }
};

/** A tab under Playwright, or a plain Chromium process whose tab is told what to do. */
async function underPlaywright(o) {
  const ctx = await browser.newContext();
  const open = async () => {
    const page = await ctx.newPage();
    await page.goto(`${o.url}${o.scope}?markup`);
    await page.waitForFunction(() => window.p);
    await page.evaluate(async () => {
      await p.start();
      await p.controlled;
    });
    return page;
  };
  const streams = (page, tag) =>
    page.evaluate(async (tag) => {
      await Promise.all(
        ["tick", "quiet", "tick", "quiet"].map((mode, n) =>
          fetch(`${p.T}/events?mode=${mode}&who=${tag}-${n}`),
        ),
      );
    }, tag);
  return {
    open,
    streams,
    // As a person's close, which runs `beforeunload` too.
    close: (page) => page.close({ runBeforeUnload: true }),
    async reload(page) {
      await page.reload({ waitUntil: "commit" });
      await page.waitForFunction(() => window.p);
      await page.evaluate(() => p.start());
    },
    async image(page) {
      return page.evaluate(() => {
        const image = document.getElementById("markup");
        return !image.complete
          ? "pending"
          : image.naturalWidth
            ? "loaded"
            : "broken";
      });
    },
    stop: () => ctx.close(),
  };
}

async function plain(o) {
  const profile = mkdtempSync(join(tmpdir(), "zt-proto-profile-"));
  let child;
  const flags = [
    ...(process.env.HEADED ? [] : ["--headless=new"]),
    "--no-sandbox",
    "--disable-gpu",
    "--no-first-run",
    "--disable-popup-blocking",
    "--password-store=basic",
    "--use-mock-keychain",
    `--user-data-dir=${profile}`,
  ];
  const tabs = () =>
    o.log
      .filter((e) => e.from === "page" && e.event === "ready")
      .map((e) => e.id);
  let opened = 0;
  return {
    async open() {
      // The first tab opens a blank one beside it, so that closing it does not end the browser.
      if (!child)
        child = spawn(
          chromium.executablePath(),
          [
            ...flags,
            `${o.url}${o.scope}?markup&scenario=told${process.env.NOSPARE ? "" : "&spare"}`,
          ],
          { detached: true, stdio: "ignore" },
        );
      else o.command(tabs()[0], { cmd: "open" });
      opened += 1;
      await waitFor("tab", () => tabs().length >= opened);
      return tabs()[opened - 1];
    },
    async streams(tab, tag) {
      o.command(tab, { cmd: "streams", tag });
    },
    async close(tab) {
      if (process.env.QUIT) process.kill(child.pid, process.env.QUIT);
      else o.command(tab, { cmd: "close" });
    },
    async reload(tab) {
      o.command(tab, { cmd: "reload" });
      await waitFor(
        "reload",
        () =>
          o.log.filter((e) => e.event === "ready" && e.id !== tab).length >= 1,
      );
    },
    async image() {
      const id = tabs().at(-1);
      o.command(id, { cmd: "image" });
      await waitFor("image", () => o.log.some((e) => e.event === "image"));
      return o.log.findLast((e) => e.event === "image").state;
    },
    exited: () => child.exitCode !== null || child.signalCode !== null,
    async stop() {
      try {
        process.kill(-child.pid, "SIGKILL");
      } catch {}
      await sleep(300);
      rmSync(profile, { recursive: true, force: true, maxRetries: 3 });
    },
  };
}

async function once(name, scenario, i) {
  const variant = VARIANTS[name];
  const o = await startOrigin(deployment, `${name}-${scenario}-${i}`, {
    ...variant,
    locks: true,
    network: variant.routed ? deployment.url : "",
  });
  const it = await (browser ? underPlaywright(o) : plain(o));
  const tag = `${name}.${scenario}.${i}.`;
  try {
    const a = await it.open();
    await it.streams(a, `${tag}a`);
    await waitFor(
      "streams of the first tab",
      () => app.under(`${tag}a-`).length === 4,
    );
    let b;
    await waitFor("session", () => o.sessions.size === 1);
    const old = [...o.sessions];
    let endedByTheSecondTab;
    if (scenario === "close-of-two") {
      b = await it.open();
      await it.streams(b, `${tag}b`);
      await waitFor(
        "streams of the second tab",
        () => app.under(`${tag}b-`).length === 4,
      );
      endedByTheSecondTab = old.filter((id) => deployment.over.has(id)).length;
    }
    const at = Date.now();
    await (scenario === "reload" ? it.reload(a) : it.close(a));
    let endedMs;
    while (Date.now() - at < SETTLE) {
      if (endedMs === undefined && old.every((id) => deployment.over.has(id)))
        endedMs = Date.now() - at;
      await sleep(10);
    }
    return {
      endedByTheSecondTab,
      oldLive: old.filter((id) => !deployment.over.has(id)).length,
      live: o.live().length,
      held: app.under(`${tag}a-`).length,
      heldOther: app.under(`${tag}b-`).length,
      goodbye: old.filter((id) => deployment.ended.includes(id)).length,
      terminate: old.filter((id) =>
        deployment.asked["/terminate"].some((body) => body.session === id),
      ).length,
      beacons: o.log
        .filter((e) => e.event === "end-beacon")
        .map((e) => `${e.type}: ${e.error ? "throws" : `queued ${e.queued}`}`),
      endedMs,
      exited: it.exited?.(),
      image: scenario === "reload" ? await it.image(a) : undefined,
    };
  } catch (error) {
    if (process.env.DEBUG)
      console.log(
        "FAILED",
        name,
        scenario,
        i,
        error.message,
        "atApp",
        app.under(tag),
        o.log
          .filter((e) => e.event !== "socket-open")
          .map(
            (e) =>
              `${e.from}:${e.event}${e.path ? ` ${e.path}` : ""}${e.n ? ` n${e.n}` : ""}`,
          )
          .join(" | "),
        "missed",
        o.missed,
      );
    throw error;
  } finally {
    await it.stop();
    o.stop();
  }
}

/** How often each value came, such as `0×18 4×2`. */
const tally = (values) => {
  const n = new Map();
  for (const v of values) n.set(v, (n.get(v) ?? 0) + 1);
  return [...n]
    .sort()
    .map(([v, times]) => `${v}×${times}`)
    .join(" ");
};
for (const name of names) {
  for (const scenario of scenarios) {
    const results = [];
    let next = 0;
    await Promise.all(
      Array.from({ length: CONCURRENCY }, async () => {
        while (next < N) {
          const i = next++;
          try {
            results.push(await once(name, scenario, i));
          } catch (error) {
            results.push({ failed: error.message.split("\n")[0] });
          }
        }
      }),
    );
    const ok = results.filter((r) => !r.failed);
    const ms = ok
      .map((r) => r.endedMs)
      .filter((v) => v !== undefined)
      .sort((x, y) => x - y);
    const beacons = ok.flatMap((r) => r.beacons);
    console.log(
      `${name} ${scenario}:`,
      JSON.stringify({
        runs: ok.length,
        oldSessionStillLive: tally(ok.map((r) => r.oldLive)),
        sessionsLive: tally(ok.map((r) => r.live)),
        streamsHeldOfTheTab: tally(ok.map((r) => r.held)),
        ...(scenario === "close-of-two"
          ? {
              streamsHeldOfTheOther: tally(ok.map((r) => r.heldOther)),
              sessionEndedWhenTheSecondTabOpened: tally(
                ok.map((r) => r.endedByTheSecondTab),
              ),
            }
          : {}),
        browserExited: tally(ok.map((r) => r.exited)),
        goodbyeToAgent: ok.reduce((s, r) => s + r.goodbye, 0),
        terminateToBroker: ok.reduce((s, r) => s + r.terminate, 0),
        ...(ms.length
          ? { endedAfterMs: [ms[0], ms[ms.length >> 1], ms.at(-1)] }
          : {}),
        ...(beacons.length ? { beacons: tally(beacons) } : {}),
        ...(scenario === "reload"
          ? { img: tally(ok.map((r) => r.image)) }
          : {}),
        ...(results.length > ok.length
          ? {
              failed: tally(
                results.filter((r) => r.failed).map((r) => r.failed),
              ),
            }
          : {}),
      }),
    );
  }
}

await browser?.close();
app.stop();
await deployment.stop();
process.exit(0);
