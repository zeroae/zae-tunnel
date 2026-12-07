import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { parse } from "yaml";
import { findPackage } from "./ci/find-release-package.mjs";

const workflow = (name) =>
  parse(
    readFileSync(
      new URL(`../.github/workflows/${name}.yml`, import.meta.url),
      "utf8",
    ),
  );
const repo = "test/project";
const sha = "a".repeat(40);
const run = {
  id: 62,
  path: ".github/workflows/checks.yml",
  event: "push",
  head_sha: sha,
  head_branch: "main",
  repository: { full_name: repo },
  head_repository: { full_name: repo },
  status: "completed",
};
const artifact = {
  id: 37,
  name: "release-sdk",
  expired: false,
  workflow_run: { id: 62, head_sha: sha },
};

test("only the same checkout's main-push Checks artifact can provide a release package", async () => {
  for (const delta of [
    {},
    { event: "pull_request" },
    { head_branch: "feature" },
    { head_sha: "other" },
    { path: ".github/workflows/other.yml" },
    { repository: { full_name: "elsewhere/repo" } },
    { head_repository: { full_name: "fork/repo" } },
  ]) {
    let requests = 0;
    const read = (path) => {
      requests++;
      if (requests === 1) {
        assert.match(path, /^actions\/workflows\/checks.yml\/runs\?/);
        const query = new URLSearchParams(path.split("?")[1]);
        assert.deepEqual(Object.fromEntries(query), {
          branch: "main",
          head_sha: sha,
          event: "push",
        });
        return { workflow_runs: [{ ...run, ...delta }] };
      }
      assert.equal(path, "actions/runs/62/artifacts?name=release-sdk");
      return { artifacts: [artifact] };
    };
    const found = await findPackage({ repo, sha, name: "release-sdk", read });
    const valid = Object.keys(delta).length === 0;
    assert.deepEqual(found, valid ? { run: 62, id: 37 } : undefined);
    assert.equal(requests, valid ? 2 : 1);
  }
});

test("an expired, missing, misnamed or differently sourced package leaves the local build selected", async () => {
  for (const artifacts of [
    [],
    [{ ...artifact, expired: true }],
    [{ ...artifact, name: "other" }],
    [{ ...artifact, workflow_run: { id: 123, head_sha: sha } }],
    [{ ...artifact, workflow_run: { id: 62, head_sha: "other" } }],
  ]) {
    const read = (path) =>
      path.includes("/workflows/") ? { workflow_runs: [run] } : { artifacts };
    assert.equal(
      await findPackage({ repo, sha, name: "release-sdk", read }),
      undefined,
    );
  }
});

test("Checks publishes before testing only on main pushes, and both consumers download by artifact ID", () => {
  const checks = workflow("checks").jobs["lint-and-packages"].steps;
  const build = checks.findIndex((s) => s.run === "pnpm build");
  const attest = checks.findIndex((s) => s.run === "pnpm run test:built");
  assert.ok(build >= 0 && attest > build);
  for (const [name, flow] of [
    ["release-cdk", "deploy-test"],
    ["release-sdk", "examples"],
  ]) {
    const upload = checks.findIndex((s) => s.with?.name === name);
    assert.ok(build < upload && upload < attest);
    assert.equal(
      checks[upload].if,
      "github.event_name == 'push' && github.ref == 'refs/heads/main'",
    );
    const steps = workflow(flow).jobs.build.steps;
    assert.ok(
      steps.some(
        (s) =>
          s.id === "package" &&
          s.run === `node scripts/ci/find-release-package.mjs ${name}`,
      ),
    );
    const download = steps.find((s) => s.with?.["artifact-ids"]);
    assert.equal(download.if, "steps.package.outputs.id != ''");
    assert.equal(download.with["run-id"], "${{ steps.package.outputs.run }}");
    assert.equal(
      download.with["artifact-ids"],
      "${{ steps.package.outputs.id }}",
    );
    assert.equal(download.with["digest-mismatch"], "error");
    assert.ok(
      steps.some(
        (s) =>
          s.if?.includes("steps.package.outputs.id == ''") &&
          s.run?.startsWith("pnpm --filter "),
      ),
    );
  }
});

test("a trusted in-progress build can publish while Deploy is looking", async () => {
  let attempts = 0;
  const read = (path) =>
    path.includes("/workflows/")
      ? { workflow_runs: [{ ...run, status: "in_progress" }] }
      : { artifacts: ++attempts === 2 ? [artifact] : [] };
  assert.deepEqual(
    await findPackage({ repo, sha, name: "release-sdk", read, wait: 10 }),
    { run: 62, id: 37 },
  );
});

test("the restore steps place the Lambda and SDK under their real package exports", (t) => {
  const root = mkdtempSync(join(tmpdir(), "zae-restore-package-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  for (const [flow, pkg, files] of [
    [
      "deploy-test",
      "zae-tunnel-cdk",
      [".jsii", "dist/broker.zip", "dist/index.js"],
    ],
    ["examples", "zae-tunnel", ["core.wasm", "browser.js", "index.js"]],
  ]) {
    const cwd = join(root, flow);
    const stage = join(cwd, "temp", "release-package");
    mkdirSync(join(cwd, "packages", pkg), { recursive: true });
    mkdirSync(join(stage, "dist"), { recursive: true });
    for (const file of files) writeFileSync(join(stage, file), file);
    const restore = workflow(flow).jobs.build.steps.find(
      (s) => s.if === "steps.package.outputs.id != ''" && s.run,
    );
    execFileSync("bash", ["-eo", "pipefail", "-c", restore.run], {
      cwd,
      env: { PATH: process.env.PATH, RUNNER_TEMP: join(cwd, "temp") },
    });
    for (const file of files) {
      const target = flow === "examples" ? join("dist", file) : file;
      assert.equal(
        readFileSync(join(cwd, "packages", pkg, target), "utf8"),
        file,
      );
    }
  }
});
