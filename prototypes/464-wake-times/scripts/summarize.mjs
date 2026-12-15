// PROTOTYPE #464: parts and percentiles of the wakes in a .jsonl file. usage: node summarize.mjs file.jsonl [--md]
import { readFileSync } from "node:fs";
import { percentile } from "./lib.mjs";
const rows = readFileSync(process.argv[2], "utf8").trim().split("\n").map((l) => JSON.parse(l));
const f = (x) => (x == null || Number.isNaN(x) ? null : +x.toFixed(2));
const parts = rows.map((r) => {
  const ok = r.ok;
  if (!ok) return { i: r.i, quick: r.quick, total: null };
  const w = r.waker, fw = r.firstWaker;
  const total = ok.headers_at - r.t0;
  const p = {
    i: r.i, quick: r.quick, total,
    notice: fw ? fw.t0 - r.t0 : null, // from the request to the waker's start
    wakeCall: w ? w.t_call_end - w.t_call_start : null,
    start: ok.boot && w ? +ok.boot - w.t_call_end : null, // call returns to the program's process 1 begins
    program: ok.boot && ok.procStart ? +ok.procStart - +ok.boot : null,
    upToByte: ok.procStart ? ok.headers_at - +ok.procStart : null,
    session: ok.headers_at - ok.sent,
    attempts: r.nAttempts,
  };
  return p;
});
for (const p of parts) console.log(JSON.stringify(Object.fromEntries(Object.entries(p).map(([k, v]) => [k, typeof v === "number" ? f(v) : v]))));
const ts = parts.map((p) => p.total).filter((x) => x != null);
const stat = (xs) => ({ n: xs.length, median: f(percentile(xs, 50)), p90: f(percentile(xs, 90)), max: f(Math.max(...xs)), min: f(Math.min(...xs)) });
console.log("ALL", JSON.stringify(stat(ts)));
console.log("QUICK", JSON.stringify(stat(parts.filter((p) => p.quick && p.total != null).map((p) => p.total))));
console.log("LATER", JSON.stringify(stat(parts.filter((p) => !p.quick && p.total != null).map((p) => p.total))));
for (const k of ["notice", "wakeCall", "start", "program", "upToByte", "session"]) console.log(k, JSON.stringify(stat(parts.map((p) => p[k]).filter((x) => x != null))));
console.log("failed", rows.length - ts.length);
