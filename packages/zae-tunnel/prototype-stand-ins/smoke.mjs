import { setup, report } from "./lib.mjs";
const s = await setup();
try {
  const a = await s.tab("a", { person: "alice" });
  report("smoke", {
    small: await a.evaluate(() => T.name(async () => (await (await T.svc.fetch("/small")).text()))),
    dl: await a.evaluate(() => T.download(5_000_000)),
    up: await a.evaluate(() => T.upload(3_000_000)),
    sessions: s.deployment.asked["/sessions"].length,
    logs: s.logs,
  });
} catch (e) { console.log("FAILED", e); }
await s.stop();
process.exit(0);
