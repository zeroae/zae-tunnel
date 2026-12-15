import { setup, report, sleep } from "./lib.mjs";
const s = await setup();
try {
  const a = await s.tab("a", { person: "alice" });
  console.log(await a.evaluate(() => T.name(() => T.svc.fetch("/small"))));
  await a.close();
  await sleep(500);
  const b = await s.tab("b", { person: "alice", start: { window: 262144 } });
  console.log(await b.evaluate(() => T.name(() => T.svc.fetch("/small"))));
  console.log(JSON.stringify((await b.evaluate(() => T.link.dump())).trace.slice(-12)));
} catch (e) { console.log("FAILED", e.message); }
await s.stop(); process.exit(0);
