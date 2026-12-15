// PROTOTYPE #464: the measuring client's parts. Throwaway.
import { execFileSync } from "node:child_process";
import { appendFileSync, existsSync, readFileSync } from "node:fs";

export const now = () => Date.now() / 1000;
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
export const aws = (...args) => {
  const out = execFileSync("aws", [...args], { encoding: "utf8", timeout: 120_000 });
  return out.trim();
};
export const awsJson = (...args) => JSON.parse(aws(...args, "--output", "json") || "null");

/** Sends GET `path` to `base` every `gap` ms until it answers 200 with `want` bytes, or `limit` s pass. */
export async function probe(base, secret, { path = "/source/16", gap = 250, limit = 120, want = 16, method = "GET", extra = {} } = {}) {
  const attempts = [];
  const t0 = now();
  let ok = null;
  while (now() - t0 < limit && !ok) {
    const sent = now();
    let rec = { sent };
    try {
      const res = await fetch(base + path, { method, headers: { "x-proto-secret": secret, ...extra }, signal: AbortSignal.timeout(60_000) });
      rec.status = res.status;
      rec.headers_at = now();
      const buf = Buffer.from(await res.arrayBuffer());
      rec.done_at = now();
      rec.bytes = buf.length;
      rec.waker = res.headers.get("x-waker");
      rec.boot = res.headers.get("x-zt-boot");
      rec.procStart = res.headers.get("x-zt-proc-start");
      rec.cfId = res.headers.get("x-amz-cf-id")?.slice(0, 8);
      rec.pop = res.headers.get("x-amz-cf-pop");
      if (res.status === 200 && buf.length === want) ok = rec;
    } catch (e) {
      rec.error = String(e.cause?.code ?? e.message);
      rec.done_at = now();
    }
    attempts.push(rec);
    if (!ok) await sleep(gap);
  }
  return { t0, attempts, ok };
}

export const percentile = (xs, p) => {
  const s = [...xs].sort((a, b) => a - b);
  if (!s.length) return null;
  const i = Math.min(s.length - 1, Math.ceil((p / 100) * s.length) - 1);
  return s[i];
};
export const log = (file, obj) => appendFileSync(file, JSON.stringify(obj) + "\n");

/** Ends every live session to the device, as an edge that stops cleanly does: the broker lets an owner have 10 at once,
 *  and AWS keeps a session of an edge that was stopped without it alive for about 20 minutes. */
export function endSessions(node) {
  const ids = aws("ssm", "describe-sessions", "--state", "Active", "--filters", `key=Target,value=${node}`, "--query", "Sessions[].SessionId", "--output", "text").split(/\s+/).filter(Boolean);
  const keep = process.env.KEEP_FILE && existsSync(process.env.KEEP_FILE) ? readFileSync(process.env.KEEP_FILE, "utf8").split(/\s+/) : [];
  for (const id of ids.filter((i) => !keep.includes(i))) { try { aws("ssm", "terminate-session", "--session-id", id); } catch {} }
  return ids.length;
}
