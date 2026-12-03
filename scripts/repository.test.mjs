// What holds for every crate and package, and for every check on a pull request.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import {
  cpSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { isDeepStrictEqual } from "node:util";
import { parse, stringify } from "yaml";

const root = join(import.meta.dirname, "..");
const run = (command, ...args) =>
  execFileSync(command, args, {
    cwd: root,
    encoding: "utf8",
    maxBuffer: 2 ** 26,
  });
const read = (path) => readFileSync(join(root, path), "utf8");

const declaredVersion = /^version = "(.+)"$/m.exec(read("Cargo.toml"))[1];

test("every crate takes its version, licence and author from the workspace", () => {
  const { packages } = JSON.parse(
    run("cargo", "metadata", "--no-deps", "--locked", "--format-version", "1"),
  );
  assert.notEqual(packages.length, 0);
  for (const crate of packages) {
    const manifest = readFileSync(crate.manifest_path, "utf8");
    for (const key of ["version", "license", "authors", "publish"]) {
      assert.match(
        manifest,
        new RegExp(`^${key}\\.workspace = true$`, "m"),
        crate.name,
      );
    }
    assert.equal(crate.version, declaredVersion, crate.name);
    assert.equal(crate.license, "MIT", crate.name);
    assert.deepEqual(crate.authors, ["Zero A.E., LLC"], crate.name);
  }
});

test("every package is packed with the declared version, the licence and its holder", (t) => {
  const packed = mkdtempSync(join(tmpdir(), "zae-tunnel-pack-"));
  t.after(() => rmSync(packed, { recursive: true }));
  run("pnpm", "-r", "pack", "--pack-destination", packed);

  const members = JSON.parse(
    run("pnpm", "-r", "list", "--json", "--depth", "-1"),
  ).filter(({ path }) => path !== root);
  const tarballs = readdirSync(packed);
  assert.notEqual(members.length, 0);
  assert.equal(tarballs.length, members.length);
  for (const { name, version } of members) {
    assert.equal(version, "0.0.0", `${name} declares a version of its own`);
  }
  for (const tarball of tarballs) {
    const file = (name) =>
      run("tar", "-xOf", join(packed, tarball), `package/${name}`);
    const manifest = JSON.parse(file("package.json"));
    assert.equal(manifest.version, declaredVersion, tarball);
    assert.equal(manifest.license, "MIT", tarball);
    assert.equal(manifest.author, "Zero A.E., LLC", tarball);
    assert.equal(file("LICENSE"), read("LICENSE"), tarball);
    const targets = [manifest.exports?.["."] ?? {}].flatMap(Object.values);
    if (manifest.name === "@zeroae/zae-tunnel-cdk") {
      // What jsii reads, and the broker's Lambda ready to deploy.
      targets.push("./.jsii", "./dist/broker.zip");
    }
    for (const target of targets) {
      assert.notEqual(
        file(target.replace("./", "")),
        "",
        `${tarball} ${target}`,
      );
    }
  }
});

test("a package packed with another of ours asks for the declared version of it", (t) => {
  const fixture = mkdtempSync(join(tmpdir(), "zae-tunnel-fixture-"));
  t.after(() => rmSync(fixture, { recursive: true }));
  for (const path of [".pnpmfile.cjs", "Cargo.toml", "pnpm-workspace.yaml"]) {
    cpSync(join(root, path), join(fixture, path));
  }
  const addPackage = (name, manifest) => {
    mkdirSync(join(fixture, "packages", name), { recursive: true });
    writeFileSync(
      join(fixture, "packages", name, "package.json"),
      JSON.stringify({
        name: `@zeroae/${name}`,
        version: "0.0.0",
        ...manifest,
      }),
    );
  };
  addPackage("lower", {});
  addPackage("upper", {
    dependencies: {
      "@zeroae/lower": "workspace:^",
      alias: "workspace:@zeroae/lower@^",
    },
    peerDependencies: { "someone-elses": ">=0.0.0" },
    peerDependenciesMeta: { "someone-elses": { optional: true } },
  });

  const pnpm = (...args) =>
    execFileSync("pnpm", args, { cwd: fixture, encoding: "utf8" });
  pnpm("install", "--offline", "--config.auto-install-peers=false");
  pnpm("--filter", "@zeroae/upper", "pack", "--pack-destination", fixture);

  const tarball = join(fixture, `zeroae-upper-${declaredVersion}.tgz`);
  const manifest = JSON.parse(
    run("tar", "-xOf", tarball, "package/package.json"),
  );
  assert.deepEqual(manifest.dependencies, {
    "@zeroae/lower": `^${declaredVersion}`,
    alias: `npm:@zeroae/lower@^${declaredVersion}`,
  });
  assert.deepEqual(manifest.peerDependencies, { "someone-elses": ">=0.0.0" });
});

// What a workflow holds that a check on a pull request may not. Only a workflow
// no pull request can start may hold a credential, so a trigger not known to be
// safe counts as a pull request's.
function credentialProblems(text) {
  const workflow = parse(text);
  const events =
    typeof workflow.on === "string" || Array.isArray(workflow.on)
      ? Object.fromEntries([workflow.on].flat().map((event) => [event, null]))
      : workflow.on;
  const safe = ([event, filter]) =>
    ["schedule", "workflow_dispatch"].includes(event) ||
    (event === "push" &&
      Object.keys(filter ?? {}).length > 0 &&
      Object.keys(filter).every(
        (key) => ["branches", "tags"].includes(key) && filter[key]?.length > 0,
      ) &&
      (filter.branches ?? []).every((branch) => branch === "main"));
  if (Object.entries(events).every(safe)) return [];

  const problems = [];
  if (!isDeepStrictEqual(workflow.permissions, { contents: "read" })) {
    problems.push("its permissions are not only `contents: read`");
  }
  for (const [name, job] of Object.entries(workflow.jobs)) {
    for (const key of ["permissions", "environment", "secrets"]) {
      if (key in job) problems.push(`its job ${name} sets ${key}`);
    }
  }
  const texts = [];
  JSON.stringify(workflow, (key, value) => {
    texts.push(key, value);
    return value;
  });
  const credential =
    /\bsecrets\b|configure-aws-credentials|AWS_(ACCESS_KEY|SECRET|SESSION_TOKEN)/i;
  for (const text of texts) {
    if (typeof text === "string" && credential.test(text)) {
      problems.push(`it names a credential: ${text}`);
    }
  }
  if ("pull_request_target" in events) {
    problems.push("it runs on pull_request_target");
  }
  return problems;
}

const checks = (changes = {}, job = {}) =>
  stringify({
    on: "pull_request",
    permissions: { contents: "read" },
    jobs: { check: { "runs-on": "ubuntu-latest", steps: [], ...job } },
    ...changes,
  });

for (const [allowed, name, text] of [
  [true, "read-only checks", checks()],
  [
    true,
    "read-only checks, with a list of events",
    checks({ on: ["push", "pull_request"] }),
  ],
  [
    true,
    "a deployment on main",
    checks({
      on: { push: { branches: ["main"] } },
      permissions: { "id-token": "write" },
    }),
  ],
  [
    true,
    "a release tag",
    checks({ on: { push: { tags: ["v*"] } } }, { environment: "real" }),
  ],
  [
    false,
    "a push to any branch",
    checks({ on: "push" }, { environment: "test" }),
  ],
  [
    false,
    "a push to a branch that is not main",
    checks(
      { on: { push: { branches: ["main", "lane/**"] } } },
      { environment: "test" },
    ),
  ],
  [
    false,
    "a push to branches left out by name",
    checks(
      { on: { push: { "branches-ignore": ["x"] } } },
      { environment: "test" },
    ),
  ],
  [
    false,
    "a push with empty branches",
    checks({ on: { push: { branches: null } } }, { environment: "test" }),
  ],
  [
    false,
    "a push with empty tags",
    checks({ on: { push: { tags: null } } }, { environment: "test" }),
  ],
  [
    false,
    "a push with no branch listed",
    checks({ on: { push: { branches: [] } } }, { environment: "test" }),
  ],
  [
    false,
    "a push with no tag listed",
    checks({ on: { push: { tags: [] } } }, { environment: "test" }),
  ],
  [
    false,
    "a push with main and empty tags",
    checks(
      { on: { push: { branches: ["main"], tags: null } } },
      { environment: "test" },
    ),
  ],
  [
    true,
    "a scheduled run",
    checks({ on: { schedule: [] } }, { environment: "test" }),
  ],
  [false, "no permissions block", checks({ permissions: undefined })],
  [false, "write-all", checks({ permissions: "write-all" })],
  [
    false,
    "a second permission",
    checks({ permissions: { contents: "read", packages: "write" } }),
  ],
  [
    false,
    "a token for AWS",
    checks({ permissions: { contents: "read", "id-token": "write" } }),
  ],
  [
    false,
    "permissions on a job",
    checks({}, { permissions: { contents: "write" } }),
  ],
  [false, "an environment", checks({}, { environment: "test" })],
  [false, "inherited secrets", checks({}, { secrets: "inherit" })],
  [false, "a secret", checks({}, { env: { TOKEN: "${{ secrets.TOKEN }}" } })],
  [
    false,
    "a secret in another case",
    checks({}, { env: { TOKEN: "${{ Secrets.TOKEN }}" } }),
  ],
  [
    false,
    "a secret after a line break",
    checks({}, { steps: [{ run: "x ${{\nsecrets.TOKEN }}" }] }),
  ],
  [
    false,
    "a secret after a tab",
    checks({}, { steps: [{ run: "x ${{\tsecrets.TOKEN }}" }] }),
  ],
  [
    false,
    "AWS's sign-in action",
    checks(
      {},
      { steps: [{ uses: "aws-actions/configure-aws-credentials@v6" }] },
    ),
  ],
  [
    false,
    "AWS keys in its environment",
    checks({}, { env: { AWS_ACCESS_KEY_ID: "x", AWS_SECRET_ACCESS_KEY: "y" } }),
  ],
  [
    false,
    "a push of a tag and to all branches but one",
    checks(
      { on: { push: { tags: ["v*"], "branches-ignore": ["x"] } } },
      { environment: "test" },
    ),
  ],
  [
    false,
    "pull_request_target",
    checks({ on: "pull_request_target", permissions: "write-all" }),
  ],
  [
    false,
    "a run after the checks",
    checks({
      on: { workflow_run: { workflows: ["Checks"] } },
      permissions: "write-all",
    }),
  ],
  [
    false,
    "a comment",
    checks({ on: ["issue_comment"] }, { environment: "test" }),
  ],
  [
    false,
    "a called workflow",
    checks({ on: { workflow_call: {} } }, { environment: "test" }),
  ],
  [
    false,
    "a push and a pull request",
    checks({ on: { push: {}, pull_request: {} } }, { environment: "test" }),
  ],
]) {
  test(`a workflow with ${name} is ${allowed ? "allowed" : "refused"}`, () => {
    assert.equal(credentialProblems(text).length === 0, allowed, text);
  });
}

test("no check on a pull request can hold a credential", () => {
  const workflows = readdirSync(join(root, ".github/workflows"));
  assert.notEqual(workflows.length, 0);
  for (const name of workflows) {
    assert.deepEqual(
      credentialProblems(read(`.github/workflows/${name}`)),
      [],
      name,
    );
  }
});
