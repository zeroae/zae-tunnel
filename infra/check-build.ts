// Checks that a deployment's broker shows the build that was deployed, since a
// changed Lambda may go on answering from its old program for a moment:
//
//   node check-build.ts <cdk's outputs file> <stack> <broker.zip> [<tries>]
//
// Or of a broker named by its address, as a release checks that the test deployment
// still shows its build once its examples have run (.github/workflows/release.yml):
//
//   node check-build.ts <the broker's URL> <broker.zip> [<tries>]
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { setTimeout } from "node:timers/promises";

const args = process.argv.slice(2);
const named = /^https?:\/\//.test(args[0] ?? "");
const [zip, tries = "30"] = args.slice(named ? 1 : 2);
const BrokerUrl: string = named
  ? args[0]
  : JSON.parse(readFileSync(args[0], "utf8"))[args[1]].BrokerUrl;
const deployed = createHash("sha256").update(readFileSync(zip)).digest("hex");

/** The JSON object at a path, or why there is none. */
async function document(
  path: string,
): Promise<{ found: Record<string, unknown> } | { why: string }> {
  const answer = await fetch(`${BrokerUrl}${path}`, {
    signal: AbortSignal.timeout(10_000),
  });
  if (!answer.ok) return { why: `status ${answer.status} at ${path}` };
  const found = await answer.json().catch(() => undefined);
  return found && typeof found === "object" && !Array.isArray(found)
    ? { found }
    : { why: `no document at ${path}` };
}

/**
 * The build at the standard path, in what is ours, and at release 0.1.0's path where
 * the standard path gives no document, as at a broker of 0.1.x (spec #360, decision 45).
 */
async function shown(): Promise<unknown> {
  try {
    const standard = await document("/.well-known/oauth-protected-resource");
    if ("found" in standard) {
      const ours = standard.found.zae_tunnel as
        | Record<string, unknown>
        | undefined;
      return typeof ours?.build === "string"
        ? ours.build
        : `no zae_tunnel.build at /.well-known/oauth-protected-resource`;
    }
    const old = await document("/.well-known/zae-tunnel");
    return "found" in old ? old.found.build : `${standard.why}, ${old.why}`;
  } catch (error) {
    return error;
  }
}

let last: unknown;
for (let left = Number(tries); left > 0; left--) {
  last = await shown();
  if (last === deployed) {
    console.log(`${BrokerUrl} shows build ${deployed}`);
    process.exit(0);
  }
  if (left > 1) await setTimeout(1000);
}
console.error(`${BrokerUrl} does not show build ${deployed}, but ${last}`);
process.exit(1);
