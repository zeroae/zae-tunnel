// The versions of AWS's agent and client that the pairings run against: those pinned on
// main, or those of a pull request that the drift workflow opened, at its head.
//
//   node scripts/pairings/pins.mjs [<pull request number>]
//
// It prints them, and hands them to the workflow's next jobs as `aws-agent` and
// `aws-client`. A pull request of another branch than the drift workflow's is refused.
import { readFileSync } from "node:fs";
import { github, output } from "../upstream-drift/github.mjs";
import { PINS } from "../upstream-drift/upstreams.mjs";
import { fromDrift, version } from "./parts.mjs";

const NAMES = { "aws-agent": "AWS's agent", "aws-client": "AWS's client" };

const [pull] = process.argv.slice(2);
let read = (name) => readFileSync(`${PINS}/${name}/version.txt`, "utf8");
if (pull) {
  if (!/^\d+$/.test(pull))
    throw new Error(`${pull} is no pull request's number`);
  const { head } = fromDrift(github("GET", `pulls/${pull}`));
  read = (name) => {
    const path = `contents/${PINS}/${name}/version.txt?ref=${head.sha}`;
    return Buffer.from(github("GET", path).content, "base64").toString();
  };
}
for (const [name, title] of Object.entries(NAMES)) {
  const pinned = version(read(name).trim(), title);
  console.log(`${title}: ${pinned}`);
  output(name, pinned);
}
