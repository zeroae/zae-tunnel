// Puts a proposal on the one branch for it, with the one pull request of that branch.
// Run it in a checkout of main.
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { BOT, github, output, owner } from "./github.mjs";
import { inWords, marker, readProposal } from "./proposal.mjs";
import { PINS } from "./upstreams.mjs";

const BRANCH = "upstream/drift";
const EMAIL = `41898282+${BOT}@users.noreply.github.com`;

const git = (args, { env, input } = {}) =>
  execFileSync(
    "git",
    // `gh` has the token, and it is kept nowhere else.
    [
      "-c",
      "credential.helper=",
      "-c",
      "credential.helper=!gh auth git-credential",
      ...args,
    ],
    { encoding: "utf8", input, env: { ...process.env, ...env } },
  ).trim();

const changes = readProposal(process.argv[2]);
const title = `chore(upstream): ${changes
  .map((it) => `${it.title} is pinned at ${it.to}`)
  .join(" and ")}`;
const body = `${marker(changes)}
A newer version is out than the one that is pinned in \`${PINS}/\`. This pull request pins it, with the wire manifest at that version. The version that our agent reports is the one pinned for AWS's agent.

${changes.map(inWords).join("\n")}
The workflow \`upstream-drift.yml\` opened this with its own token, so the checks wait: somebody with write access presses **Approve workflows to run**. What our code needs to follow the change goes on this branch. The workflow leaves a branch alone that holds a commit of somebody else's.
`;

/** Main with the proposal in it, as a commit that no branch has yet. */
function commit() {
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-index-"));
  const env = {
    GIT_INDEX_FILE: join(folder, "index"),
    GIT_AUTHOR_NAME: BOT,
    GIT_AUTHOR_EMAIL: EMAIL,
    GIT_COMMITTER_NAME: BOT,
    GIT_COMMITTER_EMAIL: EMAIL,
  };
  try {
    git(["read-tree", "HEAD"], { env });
    for (const { name, files } of changes) {
      for (const [file, input] of Object.entries(files)) {
        const blob = git(["hash-object", "-w", "--stdin"], { input });
        const entry = `100644,${blob},${PINS}/${name}/${file}`;
        git(["update-index", "--add", "--cacheinfo", entry], { env });
      }
    }
    const tree = git(["write-tree"], { env });
    return git(["commit-tree", tree, "-p", "HEAD", "-m", title], { env });
  } finally {
    rmSync(folder, { recursive: true });
  }
}

/** The commit that the branch is at on GitHub, if there is such a branch. */
function branchHead() {
  const head = git(["ls-remote", "origin", `refs/heads/${BRANCH}`]).split(
    "\t",
  )[0];
  if (head) git(["fetch", "--quiet", "origin", head]);
  return head;
}

/** Whether a pull request with this commit at its head was merged. */
const merged = (head) =>
  pulls.some((it) => it.merged_at && it.head.sha === head);

/** Whether every commit of the branch that main lacks is the workflow's own. */
function ours(head) {
  const emails = git(["log", "--format=%ae%n%ce", `HEAD..${head}`]);
  return emails.split("\n").every((it) => it === "" || it === EMAIL);
}

/** Puts the proposal on the branch, if it is not what is there already. */
function push(head) {
  const proposed = commit();
  const tree = (of) => git(["rev-parse", `${of}:${PINS}`]);
  if (head && tree(head) === tree(proposed)) return false;
  if (head && !merged(head) && !ours(head)) {
    throw new Error(
      `${BRANCH} holds a commit of somebody else's, so it is left as it is. Merge its pull request, or delete the branch, and the next run proposes this: ${title}`,
    );
  }
  // Only if the branch is as it was read.
  const lease = `--force-with-lease=refs/heads/${BRANCH}:${head}`;
  const to = `${proposed}:refs/heads/${BRANCH}`;
  git(["push", "--quiet", lease, "origin", to]);
  return true;
}

const pulls = github("GET", `pulls?state=all&head=${owner}:${BRANCH}`);
const open = pulls.find((it) => it.state === "open" && it.base.ref === "main");
const pushed = push(branchHead());
let { html_url: url, number } = open ?? {};
// Whether this run wrote the body. Writing it drops the pairings' results that were in
// it, so the workflow then runs the pairings again (upstream-drift.yml, `pairings`).
let written = false;
if (!open) {
  const made = { title, body, head: BRANCH, base: "main" };
  ({ html_url: url, number } = github("POST", "pulls", made));
  written = true;
} else if (pushed || !open.body?.includes(marker(changes))) {
  github("PATCH", `pulls/${open.number}`, { title, body });
  written = true;
}
console.log(url);
output("url", url);
output("number", number);
output("written", written);
