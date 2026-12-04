// The versions of AWS's agent and client that the pairings run against: those pinned on
// main, or those of a pull request that the drift workflow opened, at its head.
//
//   node scripts/pairings/pins.mjs [<pull request number>]
//
// It prints them, and hands them to the workflow's next jobs as `aws-agent` and
// `aws-client`. A pull request of another branch than the drift workflow's is refused.
import { readFileSync } from "node:fs";
import { github, output } from "../upstream-drift/github.mjs";
import { version } from "./parts.mjs";

/** The branch that the drift workflow opens its pull request from. */
const DRIFT = "upstream/drift";

const NAMES = { "aws-agent": "AWS's agent", "aws-client": "AWS's client" };

const [pull] = process.argv.slice(2);
let read = (name) => readFileSync(`upstream/${name}/version.txt`, "utf8");
if (pull) {
  if (!/^\d+$/.test(pull))
    throw new Error(`${pull} is no pull request's number`);
  const { head, base } = github("GET", `pulls/${pull}`);
  if (head.ref !== DRIFT || head.repo?.full_name !== base.repo.full_name) {
    throw new Error(
      `#${pull} is not the drift workflow's pull request, from ${DRIFT}`,
    );
  }
  read = (name) => {
    const path = `contents/upstream/${name}/version.txt?ref=${head.sha}`;
    return Buffer.from(github("GET", path).content, "base64").toString();
  };
}
for (const [name, title] of Object.entries(NAMES)) {
  const pinned = version(read(name).trim(), title);
  console.log(`${title}: ${pinned}`);
  output(name, pinned);
}
