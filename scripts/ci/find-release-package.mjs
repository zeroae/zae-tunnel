// Find the package built by Checks for this exact main commit. Only the Linux
// build jobs read across runs. The AWS-authorized jobs consume their own build.
import { execFileSync } from "node:child_process";
import { appendFileSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";

export async function findPackage({ repo, sha, name, read, wait = 0 }) {
  const deadline = Date.now() + wait;
  const path = "actions/workflows/checks.yml/runs";
  const query = new URLSearchParams({
    branch: "main",
    head_sha: sha,
    event: "push",
  });
  for (;;) {
    const { workflow_runs } = read(`${path}?${query}`);
    const runs = workflow_runs.filter(
      (r) =>
        r.path === ".github/workflows/checks.yml" &&
        r.event === "push" &&
        r.head_branch === "main" &&
        r.head_sha === sha &&
        r.repository?.full_name === repo &&
        r.head_repository?.full_name === repo,
    );
    for (const run of runs) {
      const { artifacts } = read(
        `actions/runs/${run.id}/artifacts?name=${name}`,
      );
      const artifact = artifacts.find(
        (a) =>
          !a.expired &&
          a.name === name &&
          a.workflow_run?.id === run.id &&
          a.workflow_run.head_sha === sha,
      );
      if (artifact) return { run: run.id, id: artifact.id };
    }
    if (!runs.some((r) => r.status !== "completed") || Date.now() >= deadline)
      return;
    await sleep(Math.min(5000, deadline - Date.now()));
  }
}

if (import.meta.main) {
  const repo = process.env.GITHUB_REPOSITORY;
  const sha = process.env.GITHUB_SHA;
  const name = process.argv[2];
  if (!["release-cdk", "release-sdk"].includes(name))
    throw Error("Unknown package");
  const read = (path) =>
    JSON.parse(
      execFileSync("gh", ["api", `repos/${repo}/${path}`], {
        encoding: "utf8",
        timeout: 15000,
      }),
    );
  let found;
  if (process.env.GITHUB_REF === "refs/heads/main") {
    try {
      // Deploy starts alongside Checks. Examples usually starts after Deploy.
      found = await findPackage({
        repo,
        sha,
        name,
        read,
        wait: name === "release-cdk" ? 60000 : 0,
      });
    } catch (error) {
      console.warn(`Artifact lookup unavailable: ${error.message}`);
    }
  }
  if (found) {
    console.log(
      `Using ${name} artifact ${found.id} from Checks run ${found.run} for ${sha}`,
    );
    appendFileSync(
      process.env.GITHUB_OUTPUT,
      `run=${found.run}\nid=${found.id}\n`,
    );
  } else {
    console.log(`Building ${name} locally for ${sha}`);
  }
}
