// Opens an issue for triage for each proposed version whose wire manifest is not that of
// the version that is pinned. Run it in a checkout of main.
import { BOT, every, github } from "./github.mjs";
import { inWords, marker, readProposal } from "./proposal.mjs";

const TRIAGE = "triage:needs-triage";

const [folder, pull] = process.argv.slice(2);
const changes = readProposal(folder).filter(({ diff }) => diff);
const opened = every(
  `issues?state=all&creator=${encodeURIComponent(BOT)}&per_page=100`,
).filter((it) => it.user.login === BOT && !it.pull_request);

for (const change of changes) {
  // At the start, where nothing of AWS's is.
  const mark = marker([change]);
  if (opened.some(({ body }) => body?.startsWith(mark))) continue;
  const issue = github("POST", "issues", {
    title: `The wire manifest of ${change.title} ${change.to} is not that of ${change.from}`,
    body: `${mark}
AWS changed what its agent or its client sends or takes. ${pull} pins the version. Does our session layer have to follow?

${inWords(change)}`,
    type: "Task",
    labels: [TRIAGE, "origin:alarm"],
  });
  console.log(issue.html_url);
  if (!issue.labels?.some(({ name }) => name === TRIAGE)) {
    throw new Error(`${issue.html_url} has no label ${TRIAGE}`);
  }
}
