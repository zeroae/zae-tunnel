// PROTOTYPE (#472). The window of credit and the rate: 40 MB each way, 3 runs.
import { median, setup, sleep } from "./lib.mjs";

const s = await setup();
const N = 60_000_000;
try {
  for (const [mode, window] of [
    ["plain"],
    ["shared", 64 << 10],
    ["shared", 256 << 10],
    ["shared", 1 << 20],
    ["shared", 4 << 20],
    ["plain"],
  ]) {
    const tab = await s.tab(`${mode}${window ?? ""}`, {
      person: "alice",
      shared: mode === "shared",
      start: { window },
    });
    await tab.evaluate(() => T.download(20_000_000));
    await tab.evaluate(() => T.upload(20_000_000));
    const up = [],
      down = [];
    for (let i = 0; i < 3; i += 1) {
      const u = await tab.evaluate((n) => T.upload(n), N);
      up.push(Math.round(N / 1e6 / (u.ms / 1000)));
      const d = await tab.evaluate((n) => T.download(n), N);
      down.push(Math.round(N / 1e6 / (d.ms / 1000)));
    }
    console.log(
      mode,
      window ?? "-",
      "up",
      up.join(","),
      "down",
      down.join(","),
    );
    await tab.close();
    s.deployment.endSessions();
    await sleep(300);
  }
} catch (e) {
  console.log("FAILED", e.message);
  const t = s.context.pages().at(-1);
  console.log(
    JSON.stringify((await t.evaluate(() => T.link.dump())).trace.slice(-14)),
  );
}
await s.stop();
process.exit(0);
