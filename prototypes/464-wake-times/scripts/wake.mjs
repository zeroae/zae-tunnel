// PROTOTYPE #464: N wakes of one candidate, put to sleep between them. Throwaway.
// usage: node wake.mjs <ec2|ec2h|fargate> <og|fn> <n> <out.jsonl> [--quick K] [--settle S]
//   og: the distribution whose origin group fails over to the waker
//   fn: the distribution whose CloudFront Function reads the key-value store
// Env: PROTO_SECRET, CFG (a JSON file of ids and domains, see run.sh), AWS profile.
import { readFileSync } from "node:fs";
import { aws, awsJson, now, sleep, probe, log, endSessions } from "./lib.mjs";

const [kind, mode, nArg, out, ...rest] = process.argv.slice(2);
const n = Number(nArg);
const opt = (name, d) => (rest.includes(name) ? Number(rest[rest.indexOf(name) + 1]) : d);
const quick = opt("--quick", 5); // the first K wakes follow a sleep at once
const settle = opt("--settle", 40); // seconds of sleep before the later ones
const cfg = JSON.parse(readFileSync(process.env.CFG, "utf8"))[kind.startsWith("ec2") ? "ec2" : kind];
const secret = process.env.PROTO_SECRET;
const base = "https://" + (mode === "og" ? cfg.domainOg : cfg.domainFn);
const baseOg = "https://" + cfg.domainOg;

const ec2State = () => aws("ec2", "describe-instances", "--instance-ids", cfg.instanceId, "--query", "Reservations[0].Instances[0].[State.Name,LaunchTime]", "--output", "text").split(/\s+/);
const putAwake = (v) => {
  const etag = awsJson("cloudfront-keyvaluestore", "describe-key-value-store", "--kvs-arn", cfg.kvsArn).ETag;
  const t = now();
  aws("cloudfront-keyvaluestore", "put-key", "--kvs-arn", cfg.kvsArn, "--key", "awake", "--value", v, "--if-match", etag);
  return { start: t, end: now() };
};

async function sleepTarget() {
  if (mode === "fn") { putAwake("0"); await sleep(35_000); } // the record must be seen as "asleep" before the edge is put to sleep
  if (kind === "ec2" || kind === "ec2h") {
    const [st] = ec2State();
    if (st === "running") aws("ec2", "stop-instances", "--instance-ids", cfg.instanceId, ...(kind === "ec2h" ? ["--hibernate"] : []), "--query", "StoppingInstances[0].CurrentState.Name", "--output", "text");
    const t0 = now();
    while (now() - t0 < 600) {
      if (ec2State()[0] === "stopped") return now() - t0;
      await sleep(3000);
    }
    throw new Error("did not stop");
  }
  if (kind === "fargate") {
    aws("ecs", "update-service", "--cluster", cfg.cluster, "--service", "edge", "--desired-count", "0", "--query", "service.desiredCount", "--output", "text");
    const t0 = now();
    while (now() - t0 < 300) {
      const c = Number(aws("ecs", "describe-services", "--cluster", cfg.cluster, "--services", "edge", "--query", "services[0].runningCount", "--output", "text"));
      if (c === 0) break;
      await sleep(3000);
    }
    try {
      const rr = awsJson("route53", "list-resource-record-sets", "--hosted-zone-id", cfg.zoneId, "--query", "ResourceRecordSets[?Name=='fargate.proto464.dev.zeroae.com.']|[0]");
      if (rr) aws("route53", "change-resource-record-sets", "--hosted-zone-id", cfg.zoneId, "--change-batch", JSON.stringify({ Changes: [{ Action: "DELETE", ResourceRecordSet: rr }] }));
    } catch (e) { console.log("record delete failed", e.message.slice(0, 120)); }
    return now() - t0;
  }
}

for (let i = 1; i <= n; i += 1) {
  const slept = await sleepTarget();
  const ended = endSessions(process.env.NODE_ID);
  if (i > quick) await sleep(settle * 1000);
  const t0 = now();
  let flip = null;
  let watcher = Promise.resolve();
  if (mode === "fn") {
    // Stands in for the edge's own write: the first time the edge answers, say that it is awake.
    watcher = (async () => {
      while (now() - t0 < 150) {
        try {
          const r = await fetch(baseOg + "/__edge", { headers: { "x-proto-secret": secret }, signal: AbortSignal.timeout(10000) });
          if (r.status === 200) {
            const seen = now();
            const put = putAwake("1");
            flip = { seen, put_start: put.start, put_end: put.end };
            return;
          }
        } catch {}
        await sleep(300);
      }
    })();
  }
  const result = await probe(base, secret, { gap: 250, limit: 150 });
  await watcher;
  const warm = await probe(base, secret, { limit: 5 });
  let launch = null;
  if (kind.startsWith("ec2")) launch = ec2State()[1];
  let ecs = null, dnsLog = null;
  if (kind === "fargate" && result.ok) {
    try {
      const arn = aws("ecs", "list-tasks", "--cluster", cfg.cluster, "--query", "taskArns[0]", "--output", "text");
      ecs = awsJson("ecs", "describe-tasks", "--cluster", cfg.cluster, "--tasks", arn, "--query", "tasks[0].{createdAt:createdAt,pullStartedAt:pullStartedAt,pullStoppedAt:pullStoppedAt,startedAt:startedAt,connectivityAt:connectivityAt,executionStoppedAt:executionStoppedAt}");
      const ev = awsJson("logs", "filter-log-events", "--log-group-name", "/zae-tunnel-proto-464/fargate", "--start-time", String(Math.floor(t0 * 1000)), "--filter-pattern", "dns", "--query", "events[].message");
      dnsLog = ev;
    } catch (e) { ecs = { error: e.message.slice(0, 100) }; }
  }
  const woke = result.attempts.map((a) => a.waker && JSON.parse(a.waker)).find((w) => w && w.woke);
  const first = result.attempts.find((a) => a.waker);
  const rec = {
    kind, mode, i, quick: i <= quick, slept_s: slept, sessionsEnded: ended, t0, ok: result.ok, nAttempts: result.attempts.length,
    waker: woke ?? null, firstWaker: first?.waker ? JSON.parse(first.waker) : null, flip, launch, ecs, dnsLog,
    warm_ms: warm.ok ? (warm.ok.headers_at - warm.ok.sent) * 1000 : null,
    attempts: result.attempts.map((a) => ({ s: +(a.sent - t0).toFixed(3), h: a.headers_at && +(a.headers_at - t0).toFixed(3), st: a.status, e: a.error, b: a.bytes })),
  };
  log(out, rec);
  const total = result.ok ? (result.ok.headers_at - t0).toFixed(2) : "FAILED";
  console.log(`${kind}/${mode} #${i} ${rec.quick ? "quick" : "later"} total=${total}s attempts=${rec.nAttempts}`);
}
