// PROTOTYPE #464: tables from the results/*.jsonl files. usage: node report.mjs
import { readFileSync, existsSync } from "node:fs";
import { percentile } from "./lib.mjs";
const R = new URL("../results/", import.meta.url).pathname;
const load = (f) => (existsSync(R + f) ? readFileSync(R + f, "utf8").trim().split("\n").filter(Boolean).map((l) => JSON.parse(l)) : []);
const f1 = (x) => (x == null ? "-" : x.toFixed(1));
const stat = (xs) => { const a = xs.filter((x) => x != null && !Number.isNaN(x)); return a.length ? { n: a.length, med: percentile(a, 50), p90: percentile(a, 90), max: Math.max(...a), min: Math.min(...a) } : null; };
const row = (name, xs) => { const s = stat(xs); return s ? `| ${name} | ${s.n} | ${f1(s.med)} | ${f1(s.p90)} | ${f1(s.max)} | ${f1(s.min)} |` : `| ${name} | 0 | - | - | - | - |`; };
const total = (r) => (r.ok ? r.ok.headers_at - r.t0 : null);
console.log("| series | wakes | median s | 90th s | slowest s | fastest s |\n|---|---|---|---|---|---|");
for (const [name, file] of [["EC2 stopped, origin group", "ec2-og.jsonl"], ["EC2 hibernated, origin group", "ec2h-og.jsonl"], ["EC2 stopped, function + store", "ec2-fn.jsonl"], ["Fargate at zero, origin group", "fargate-og.jsonl"], ["Fargate at zero, function + store", "fargate-fn.jsonl"], ["MicroVM resume", "mvm-resume.jsonl"], ["MicroVM new", "mvm-new.jsonl"]]) {
  const rows = load(file);
  console.log(row(name, rows.map(total)));
  const q = rows.filter((r) => r.quick);
  if (q.length) console.log(row(`  first ${q.length}, right after the sleep`, q.map(total)));
  const l = rows.filter((r) => !r.quick);
  if (l.length) console.log(row(`  the rest, after a wait`, l.map(total)));
}
console.log("\nParts of the EC2 wakes (s):\n| part | n | median | 90th | slowest |\n|---|---|---|---|---|");
for (const [name, file] of [["EC2 stopped", "ec2-og.jsonl"], ["EC2 hibernated", "ec2h-og.jsonl"]]) {
  const rows = load(file).filter((r) => r.ok);
  const P = {
    "request to the waker's start (CloudFront noticing, 1 s attempt)": (r) => r.firstWaker && r.firstWaker.t0 - r.t0,
    "the wake call (StartInstances)": (r) => r.waker && r.waker.t_call_end - r.waker.t_call_start,
    "call returns to process 1 of the machine begins (start)": (r) => r.ok.boot && r.waker && +r.ok.boot - r.waker.t_call_end,
    "process 1 to the program's start": (r) => r.ok.boot && +r.ok.procStart - +r.ok.boot,
    "the program's start to the first byte of the app": (r) => r.ok.procStart && r.ok.headers_at - +r.ok.procStart,
    "of which the request that opened the session": (r) => r.ok.headers_at - r.ok.sent,
    "the same request, session open": (r) => r.warm_ms / 1000,
  };
  for (const [p, fn] of Object.entries(P)) { const s = stat(rows.map(fn)); console.log(s ? `| ${name}: ${p} | ${s.n} | ${f1(s.med)} | ${f1(s.p90)} | ${f1(s.max)} |` : `| ${name}: ${p} | 0 | - | - | - |`); }
}
console.log("\nParts of the Fargate wakes (s):\n| part | n | median | 90th | slowest |\n|---|---|---|---|---|");
for (const [name, file] of [["og", "fargate-og.jsonl"], ["fn", "fargate-fn.jsonl"]]) {
  const rows = load(file).filter((r) => r.ok && r.ecs && r.ecs.createdAt);
  const ep = (s) => Date.parse(s) / 1000;
  const P = {
    "UpdateService returns to the task created": (r) => r.waker && ep(r.ecs.createdAt) - r.waker.t_call_end,
    "created to its address attached (connectivity)": (r) => ep(r.ecs.connectivityAt) - ep(r.ecs.createdAt),
    "created to the image pull begins": (r) => ep(r.ecs.pullStartedAt) - ep(r.ecs.createdAt),
    "the image pull": (r) => ep(r.ecs.pullStoppedAt) - ep(r.ecs.pullStartedAt),
    "created to RUNNING": (r) => ep(r.ecs.startedAt) - ep(r.ecs.createdAt),
    "RUNNING to the DNS change submitted": (r) => r.dnsLog && r.dnsLog[1] && +/at ([0-9.]+)/.exec(r.dnsLog[1])[1] - ep(r.ecs.startedAt),
    "DNS change submitted to the edge answering through CloudFront (origin group only)": (r) => (name === "og" && r.dnsLog && r.dnsLog[1] ? r.ok.headers_at - +/at ([0-9.]+)/.exec(r.dnsLog[1])[1] : null),
  };
  for (const [p, fn] of Object.entries(P)) { const s = stat(rows.map(fn)); console.log(s ? `| Fargate ${name}: ${p} | ${s.n} | ${f1(s.med)} | ${f1(s.p90)} | ${f1(s.max)} |` : `| Fargate ${name}: ${p} | 0 | - | - | - |`); }
}
