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

async function shown(): Promise<unknown> {
  try {
    const answer = await fetch(`${BrokerUrl}/.well-known/zae-tunnel`, {
      signal: AbortSignal.timeout(10_000),
    });
    return answer.ok ? (await answer.json()).build : `status ${answer.status}`;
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
