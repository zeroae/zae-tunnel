// Tells what the pairings' run found: in the body of the drift pull request it ran for,
// if any, and in an issue for triage when a pairing failed or the run did not finish.
//
//   node scripts/pairings/report.mjs <results> <pull request number, or ""> <run URL>
//
// A pull request that the drift workflow did not open keeps its body: pins.mjs refused
// it, and the run did not finish.
//
// <results> is the folder that run.mjs wrote `results.json` to; with none there, the
// run did not finish. A failure is told once in an issue that is open: a later failure
// is a comment on it.
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { BOT, every, github } from "../upstream-drift/github.mjs";
import { fromDrift, inWords, withResults } from "./parts.mjs";

const TRIAGE = "triage:needs-triage";

/** At the start of the issue's body, where nothing of AWS's is. */
const FAILED = "<!-- pairings: failed -->";

const [folder, pull, run] = process.argv.slice(2);
const file = join(folder ?? "", "results.json");
const results = existsSync(file)
  ? JSON.parse(readFileSync(file, "utf8"))
  : undefined;

/** The results into the pull request's body, when it is the drift workflow's. */
function intoBody() {
  const found = github("GET", `pulls/${pull}`);
  try {
    fromDrift(found);
  } catch (refused) {
    console.log(`${refused.message}: its body is left as it is`);
    return;
  }
  const body = withResults(found.body, results, run);
  github("PATCH", `pulls/${pull}`, { body });
}

// A body that GitHub does not give or take fails the report, once any issue is told.
let unwritten;
if (/^\d+$/.test(pull ?? "")) {
  try {
    intoBody();
  } catch (error) {
    unwritten = error;
  }
}

if (!results || results.failures.length > 0) {
  const words = inWords(results, run);
  const open = every(
    `issues?state=open&creator=${encodeURIComponent(BOT)}&per_page=100`,
  ).find(
    (it) =>
      it.user.login === BOT && !it.pull_request && it.body?.startsWith(FAILED),
  );
  if (open) {
    github("POST", `issues/${open.number}/comments`, { body: words });
    console.log(open.html_url);
  } else {
    const issue = github("POST", "issues", {
      title:
        "A pairing with AWS's agent or client failed against the real service",
      body: `${FAILED}
The weekly canary, or the run on a pull request that the drift workflow opened, found that our session layer and AWS's no longer work together, or did not finish. Did AWS change something, with or without a release? A later failure is a comment here while this is open.

${words}`,
      type: "Task",
      labels: [TRIAGE, "origin:alarm"],
    });
    console.log(issue.html_url);
    if (!issue.labels?.some(({ name }) => name === TRIAGE)) {
      throw new Error(`${issue.html_url} has no label ${TRIAGE}`);
    }
  }
}

if (unwritten) {
  throw new Error(
    `the results are not in the body of #${pull}: ${unwritten.message}`,
  );
}
