// What holds for every crate and package, and for every check on a pull request.
import assert from "node:assert/strict";
import { execFile, execFileSync, spawnSync } from "node:child_process";
import {
  copyFileSync,
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { test } from "node:test";
import { isDeepStrictEqual } from "node:util";
import { isMap, isSeq, parse, parseDocument, stringify } from "yaml";
import { LONGEST_RUN, RELEASE_GIVE_WAY } from "./examples/full.mjs";

const root = join(import.meta.dirname, "..");
const run = (command, ...args) =>
  execFileSync(command, args, {
    cwd: root,
    encoding: "utf8",
    maxBuffer: 2 ** 26,
  });
const read = (path) => readFileSync(join(root, path), "utf8");

const workflows = readdirSync(join(root, ".github/workflows"));
const declaredVersion = /^version = "(.+)"$/m.exec(read("Cargo.toml"))[1];

// A crate of the workspace as an earlier release has it on crates.io, which a test runs
// to show that release still works (spec #360, decision 60): a dev-dependency under a
// name of its own, at exactly one release. The checks of what the workspace asks of its
// own crates pass over it and nothing else.
const CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index";
const releasedFixture = (dependency) =>
  dependency.kind === "dev" &&
  !dependency.path &&
  dependency.source === CRATES_IO &&
  typeof dependency.rename === "string" &&
  /^=\d+\.\d+\.\d+$/.test(dependency.req);

test("a crate of the workspace comes from crates.io only as an earlier release that a test runs, under a name of its own", () => {
  const { packages } = JSON.parse(
    run("cargo", "metadata", "--no-deps", "--locked", "--format-version", "1"),
  );
  const members = new Set(packages.map(({ name }) => name));
  for (const { name, dependencies } of packages)
    for (const dependency of dependencies)
      if (members.has(dependency.name) && !dependency.path)
        assert.ok(
          releasedFixture(dependency),
          `${name} takes ${dependency.name} ${dependency.req} from a registry`,
        );

  // What is passed over is that alone: the same crate from crates.io as a normal or a
  // build dependency, by a path, from another registry, under its own name or at a range
  // is not.
  const fixture = {
    name: "zae-tunnel-agent",
    kind: "dev",
    path: undefined,
    source: CRATES_IO,
    rename: "zae-tunnel-agent-0-1",
    req: "=0.1.1",
  };
  assert.ok(releasedFixture(fixture));
  for (const other of [
    { kind: null },
    { kind: "build" },
    { path: "/crates/zae-tunnel-agent" },
    { source: "registry+https://example.com/index" },
    { rename: null },
    { req: "^0.1.1" },
  ])
    assert.ok(
      !releasedFixture({ ...fixture, ...other }),
      JSON.stringify(other),
    );
});

test("every crate takes its version, licence and author from the workspace", () => {
  const { packages } = JSON.parse(
    run("cargo", "metadata", "--no-deps", "--locked", "--format-version", "1"),
  );
  assert.notEqual(packages.length, 0);
  for (const crate of packages) {
    const manifest = readFileSync(crate.manifest_path, "utf8");
    for (const key of ["version", "license", "authors"]) {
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

// What goes to crates.io (#257, decisions 2 and 3): every crate of crates/, named here so
// that a new crate goes there only when someone decides it does, and its name is held.
const PUBLISHED_CRATES = [
  "zae-tunnel",
  "zae-tunnel-agent",
  "zae-tunnel-broker",
  "zae-tunnel-client",
  "zae-tunnel-core",
  "zae-tunnel-grant",
  "zae-tunnel-http",
  "zae-tunnel-issuer",
  "zae-tunnel-native",
  "zae-tunnel-pairing",
  "zae-tunnel-python",
  "zae-tunnel-types",
  "zae-tunnel-wasm",
];

test("the thirteen crates of crates/ go to crates.io and nothing else of the workspace does, and what a published crate is built on in the workspace is published too (#257)", () => {
  const { packages } = JSON.parse(
    run("cargo", "metadata", "--no-deps", "--locked", "--format-version", "1"),
  );
  const crates = resolve(root, "crates");
  const inCrates = packages
    .filter(({ manifest_path }) => resolve(manifest_path, "../..") === crates)
    .map(({ name }) => name);
  assert.deepEqual(inCrates.sort(), PUBLISHED_CRATES);

  // crates.io and no other registry, or none at all.
  const published = new Set();
  for (const { name, publish } of packages) {
    if (PUBLISHED_CRATES.includes(name)) {
      assert.deepEqual(publish, ["crates-io"], name);
      published.add(name);
    } else {
      assert.deepEqual(publish, [], `${name} is published`);
    }
  }
  // What a published crate is built on, its normal and build dependencies; Cargo drops
  // from the archive a dev-dependency that names no version, as the examples' do. An
  // earlier release that a test runs comes from crates.io, not the workspace.
  const members = new Set(packages.map(({ name }) => name));
  for (const { name, dependencies } of packages.filter((crate) =>
    published.has(crate.name),
  )) {
    for (const dependency of dependencies.filter(
      (dependency) =>
        members.has(dependency.name) && !releasedFixture(dependency),
    )) {
      if (dependency.kind === "dev" && dependency.req === "*") continue;
      assert.ok(
        published.has(dependency.name),
        `${name} is built on ${dependency.name}, which is not published`,
      );
    }
  }
});

test("a published crate asks for the workspace's others at exactly the declared version, which the root manifest states alone, and which the tag check, the npm packages and the build read (#257)", (t) => {
  const { packages } = JSON.parse(
    run("cargo", "metadata", "--no-deps", "--locked", "--format-version", "1"),
  );
  const members = new Set(packages.map(({ name }) => name));
  for (const { name, dependencies } of packages.filter((crate) =>
    PUBLISHED_CRATES.includes(crate.name),
  )) {
    // An earlier release that a test runs is asked for at that release.
    for (const dependency of dependencies.filter(
      (dependency) =>
        members.has(dependency.name) &&
        !releasedFixture(dependency) &&
        !(dependency.kind === "dev" && dependency.req === "*"),
    )) {
      assert.equal(
        dependency.req,
        `=${declaredVersion}`,
        `${name} asks for ${dependency.name} ${dependency.req}`,
      );
    }
  }

  // Each version the root manifest states of the workspace or of a crate of it is the
  // declared one, and no member states one of a crate of the workspace: each takes it
  // from the root's. The root's pin of another's crate, as the issuer's of oauth-as, is
  // held by a test of its own.
  const manifest = read("Cargo.toml");
  const stated = manifest
    .split("\n")
    .filter((line) => /^(version|zae-tunnel[\w-]*) = /.test(line))
    .flatMap((line) => [...line.matchAll(/(?<![\w-])version = "=?([^"]+)"/g)]);
  assert.ok(
    stated.length > 1,
    "the root manifest states no version of a crate",
  );
  for (const [whole, version] of stated)
    assert.equal(version, declaredVersion, whole);
  for (const { name, manifest_path, dependencies } of packages) {
    // An earlier release that a test runs is asked for at that release, by a name of
    // its own.
    const released = new Set(
      dependencies.filter(releasedFixture).map(({ rename }) => rename),
    );
    const lines = readFileSync(manifest_path, "utf8")
      .split("\n")
      .filter((line) => !released.has(line.split(" = ")[0]));
    assert.doesNotMatch(
      lines.join("\n"),
      /^zae-tunnel[\w-]* = .*\bversion\b/m,
      name,
    );
  }

  // What reads it: the tag check, the npm packages' stamping and the build of the
  // program, each from a copy of the root manifest as it is.
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-version-readers-"));
  t.after(() => rmSync(folder, { recursive: true }));
  const output = join(folder, "output");
  writeFileSync(output, "");
  const tagged = spawnSync(
    join(root, "scripts/ci/release-version.sh"),
    [`v${declaredVersion}`],
    { cwd: root, env: { PATH: process.env.PATH, GITHUB_OUTPUT: output } },
  );
  assert.equal(tagged.status, 0, String(tagged.stdout));
  assert.equal(readFileSync(output, "utf8"), `version=${declaredVersion}\n`);

  const pnpmfile = createRequire(import.meta.url)(join(root, ".pnpmfile.cjs"));
  assert.equal(
    pnpmfile.hooks.beforePacking({ version: "0.0.0" }).version,
    declaredVersion,
  );

  const repository = join(folder, "repository");
  const bin = join(folder, "bin");
  const target = "x86_64-unknown-linux-gnu";
  for (const path of ["scripts/ci", `target/${target}/release`, bin])
    mkdirSync(resolve(repository, path), { recursive: true });
  for (const path of ["scripts/ci/release-program.sh", "Cargo.toml", "LICENSE"])
    copyFileSync(join(root, path), join(repository, path));
  writeFileSync(join(repository, `target/${target}/release/zae-tunnel`), "");
  writeFileSync(
    join(repository, "scripts/python-venv.sh"),
    `python_venv() { venv_bin=${JSON.stringify(bin)}; }\n`,
  );
  for (const tool of ["cargo", "maturin"])
    writeFileSync(join(bin, tool), "#!/usr/bin/env bash\n", { mode: 0o755 });
  const built = spawnSync(
    "bash",
    [join(repository, "scripts/ci/release-program.sh"), target, "out"],
    {
      cwd: repository,
      env: { ...process.env, PATH: `${bin}:${process.env.PATH}` },
      encoding: "utf8",
    },
  );
  assert.equal(built.status, 0, built.stderr);
  assert.deepEqual(readdirSync(join(repository, "out")), [
    `zae-tunnel-${declaredVersion}-${target}.tar.gz`,
  ]);
});

test("a published crate's archive holds its entry page and the licence, and none of its tests (#257)", () => {
  const { packages } = JSON.parse(
    run("cargo", "metadata", "--no-deps", "--locked", "--format-version", "1"),
  );
  for (const crate of packages.filter(({ name }) =>
    PUBLISHED_CRATES.includes(name),
  )) {
    const folder = resolve(crate.manifest_path, "..");
    assert.ok(crate.readme, `${crate.name} names no entry page`);
    // The licence beside the crate is a copy of the repository's, as Cargo packs no file
    // from above the crate's folder.
    assert.equal(
      readFileSync(join(folder, "LICENSE"), "utf8"),
      read("LICENSE"),
      crate.name,
    );
    const files = run(
      ...["cargo", "package", "--list", "--locked", "--allow-dirty"],
      ...["--package", crate.name],
    )
      .split("\n")
      .filter(Boolean);
    for (const file of ["Cargo.toml", crate.readme, "LICENSE"])
      assert.ok(files.includes(file), `${crate.name} packs no ${file}`);
    // The tests, and the programs they run, lean on the repository: the test app, the
    // examples and its scripts, none of which is published.
    assert.deepEqual(
      files.filter((file) => /^(tests|examples|benches)\//.test(file)),
      [],
      crate.name,
    );
  }
});

test("a deployment accepts the agent of its own release", () => {
  const construct = read("packages/zae-tunnel-cdk/src/broker.ts");
  const [, lowest] = /^const LOWEST_AGENT_VERSION = "(.+)";$/m.exec(construct);

  const higher = (a, b) => a.localeCompare(b, "en", { numeric: true }) > 0;
  assert.ok(higher("0.10.0", "0.9.0"));
  assert.ok(
    !higher(lowest, declaredVersion),
    `${lowest} is higher than ${declaredVersion}`,
  );
});

// ADR-0003-001 took ADR 0003's place (#319): the decisions that the encryption rests on are
// ADR-0003-001's, so nothing but a line that says ADR 0003 is superseded, outside the ADRs and
// the research notes that are records of their day, may point at it.
test("nothing outside docs/adr/ and docs/research/ points at ADR 0003 for a decision, which ADR-0003-001 holds (#319)", () => {
  const found = run(
    "git",
    "ls-files",
    "-z",
    "--cached",
    "--others",
    "--exclude-standard",
  )
    .split("\0")
    .filter(
      (file) =>
        file &&
        !file.startsWith("docs/adr/") &&
        !file.startsWith("docs/research/") &&
        file !== "scripts/repository.test.mjs" &&
        !file.includes("/tests/aws/") &&
        existsSync(join(root, file)) &&
        !/\.(png|jpg|ico|woff2?|zip|gz|wasm|pdf)$/.test(file),
    )
    .flatMap((file) =>
      read(file)
        .split("\n")
        .map((line, at) => [file, at + 1, line])
        .filter(
          ([, , line]) =>
            /\bADR[ -]?0*3\b(?!-)|adr\/0003-sessions-/i.test(line) &&
            !/\bsuperseded\b/i.test(line) &&
            !/ADR-0003-001 superseded it/.test(line),
        )
        .map(([file, at]) => `${file}:${at}`),
    );
  assert.deepEqual(found, []);
});

// snow 0.10.3 is the version the security review read, with the fix of
// RUSTSEC-2026-0626 (finding 11 of
// docs/research/2026-12-08-security-review-before-the-first-release.md), and the one
// the second encryption protocol was measured with: its maintainer has a draft that
// removes the extension the protocol rests on, so no other version may reach a build
// unnoticed (ADR-0003-001, decision 7).
test("every crate that asks for snow asks for exactly 0.10.3, and the lock holds that version and no other (ADR-0003-001, decision 7)", () => {
  const locked = [
    ...read("Cargo.lock").matchAll(
      /^\[\[package\]\]\nname = "snow"\nversion = "([^"]+)"$/gm,
    ),
  ].map(([, version]) => version);
  assert.deepEqual(locked, ["0.10.3"], "the versions of snow in Cargo.lock");

  const { packages } = JSON.parse(
    run("cargo", "metadata", "--no-deps", "--locked", "--format-version", "1"),
  );
  const asks = packages.flatMap(({ name, dependencies }) =>
    dependencies
      .filter((dependency) => dependency.name === "snow")
      .map(({ req }) => ({ name, req })),
  );
  assert.notEqual(asks.length, 0);
  for (const { name, req } of asks) {
    assert.equal(req, "=0.10.3", `${name} asks for snow ${req}`);
  }
});

// oauth-as 1.2.0 is the version whose behaviours the issuer's tests hold, each that the
// issuer relies on (crates/zae-tunnel-issuer/tests). It is pinned once, in the root
// manifest's [workspace.dependencies], so that a bump is a reviewed change of a security
// control (scripts/ci/security-paths.sh) and fails those tests before it changes what the
// issuer does (#358; spec #360, decision 14).
test("the issuer takes oauth-as at exactly 1.2.0 from the root manifest alone, and the lock holds that version and no other (#358)", () => {
  const locked = [
    ...read("Cargo.lock").matchAll(
      /^\[\[package\]\]\nname = "oauth-as"\nversion = "([^"]+)"$/gm,
    ),
  ].map(([, version]) => version);
  assert.deepEqual(locked, ["1.2.0"], "the versions of oauth-as in Cargo.lock");

  const pinned = read("Cargo.toml").match(
    /^oauth-as = \{ version = "([^"]+)"/m,
  );
  assert.equal(pinned?.[1], "=1.2.0", "the root manifest's pin of oauth-as");

  const { packages } = JSON.parse(
    run("cargo", "metadata", "--no-deps", "--locked", "--format-version", "1"),
  );
  const asks = packages.flatMap(({ name, manifest_path, dependencies }) =>
    dependencies
      .filter((dependency) => dependency.name === "oauth-as")
      .map(({ req }) => ({ name, manifest_path, req })),
  );
  assert.deepEqual(
    [...new Set(asks.map(({ name }) => name))],
    ["zae-tunnel-issuer"],
  );
  for (const { name, manifest_path, req } of asks) {
    assert.equal(req, "=1.2.0", `${name} asks for oauth-as ${req}`);
    assert.match(
      readFileSync(manifest_path, "utf8"),
      /^oauth-as = \{ workspace = true/m,
      `${name} states its own version of oauth-as`,
    );
  }
});

test("the program and the client hold nothing that reads AWS credentials", () => {
  for (const crate of ["zae-tunnel", "zae-tunnel-client"]) {
    const tree = run(
      ...["cargo", "tree", "--locked", "--package", crate, "--all-features"],
      ...["--edges", "normal,build", "--target", "all", "--prefix", "none"],
    );
    const names = tree.split("\n").map((line) => line.split(" ")[0]);
    assert.ok(names.includes("zae-tunnel-types"), crate);
    assert.deepEqual(
      names.filter((name) => /^(aws|rusoto)/.test(name)),
      [],
      crate,
    );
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
    // Each file an export names, under its conditions however nested.
    const files = (exported) =>
      typeof exported === "string"
        ? [exported]
        : Object.values(exported ?? {}).flatMap(files);
    const targets = files(manifest.exports?.["."]);
    if (manifest.name === "@zeroae/zae-tunnel-cdk") {
      // What jsii reads, and the broker's Lambda ready to deploy.
      targets.push("./.jsii", "./dist/broker.zip");
    }
    if (manifest.name === "@zeroae/zae-tunnel") {
      // The core, as WebAssembly, which the driver loads from beside itself.
      targets.push("./dist/core.wasm");
    }
    for (const target of targets) {
      assert.notEqual(
        file(target.replace("./", "")),
        "",
        `${tarball} ${target}`,
      );
    }
  }
  // The two the release publishes pass its check as the public npm registry gets them.
  const published = ["zae-tunnel", "zae-tunnel-cdk"].map((name) =>
    join(packed, `zeroae-${name}-${declaredVersion}.tgz`),
  );
  const checked = spawnSync(
    process.execPath,
    [join(root, "scripts/ci/check-npm-tarballs.mjs"), ...published],
    { encoding: "utf8" },
  );
  assert.equal(checked.status, 0, checked.stdout + checked.stderr);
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

// The events that start a workflow, by name.
function events(workflow) {
  return typeof workflow.on === "string" || Array.isArray(workflow.on)
    ? Object.fromEntries([workflow.on].flat().map((event) => [event, null]))
    : workflow.on;
}

// Whether no pull request can start the workflow. A called workflow runs with
// what its caller grants it, so it is as safe as every workflow here that calls
// it, `callers`, by their texts; one that a called workflow calls counts as a pull
// request's, since its callers are not looked up.
function safelyStarted(workflow, callers) {
  const safe = ([event, filter]) =>
    ["schedule", "workflow_dispatch"].includes(event) ||
    (event === "workflow_call" &&
      callers !== undefined &&
      callers.every((caller) => safelyStarted(parse(caller), undefined))) ||
    (event === "push" &&
      Object.keys(filter ?? {}).length > 0 &&
      Object.keys(filter).every(
        (key) => ["branches", "tags"].includes(key) && filter[key]?.length > 0,
      ) &&
      (filter.branches ?? []).every((branch) => branch === "main"));
  return Object.entries(events(workflow)).every(safe);
}

// The texts of the workflows here whose jobs call the workflow named.
function callersOf(name) {
  return workflows
    .map((other) => read(`.github/workflows/${other}`))
    .filter((text) =>
      Object.values(parse(text).jobs ?? {}).some(({ uses }) =>
        uses?.replace(/@.*$/, "").endsWith(`.github/workflows/${name}`),
      ),
    );
}

// Whether a job holds `actions: write` alone, and only the workflow's own lines use
// it: no action and no called workflow (#254). The token reaches the repository's
// artifacts and runs, and can start a workflow by `workflow_dispatch`, as deploy-test.yml
// starts the examples, which hold AWS's role; anyone who can push a branch here can start
// one already. A pull request from a fork gets a read-only token whatever a job asks for.
const actionsOnly = (job) =>
  isDeepStrictEqual(job.permissions, { actions: "write" }) &&
  job.uses === undefined &&
  (job.steps ?? []).every(({ uses }) => uses === undefined);

// What a workflow holds that a check on a pull request may not. Only a workflow
// no pull request can start may hold a credential, so a trigger not known to be
// safe counts as a pull request's.
function credentialProblems(text, callers) {
  const workflow = parse(text);
  if (safelyStarted(workflow, callers)) return [];

  const problems = [];
  if (!isDeepStrictEqual(workflow.permissions, { contents: "read" })) {
    problems.push("its permissions are not only `contents: read`");
  }
  for (const [name, job] of Object.entries(workflow.jobs)) {
    for (const key of ["permissions", "environment", "secrets"]) {
      if (key in job && !(key === "permissions" && actionsOnly(job))) {
        problems.push(`its job ${name} sets ${key}`);
      }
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
  if ("pull_request_target" in events(workflow)) {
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

for (const [allowed, name, text, callers = []] of [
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
  [
    true,
    "a job that holds actions: write and runs only its own lines",
    checks({}, { permissions: { actions: "write" }, steps: [{ run: "gh" }] }),
  ],
  [
    false,
    "a job that holds actions: write and runs an action",
    checks(
      {},
      {
        permissions: { actions: "write" },
        steps: [{ uses: "actions/checkout@v7" }],
      },
    ),
  ],
  [
    false,
    "a job that holds actions: write and calls a workflow",
    checks(
      {},
      {
        permissions: { actions: "write" },
        steps: undefined,
        uses: "./.github/workflows/x.yml",
      },
    ),
  ],
  [
    false,
    "a job that holds actions: write and another permission",
    checks({}, { permissions: { actions: "write", contents: "read" } }),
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
    "a call from a pull request's workflow",
    checks({ on: { workflow_call: {} } }, { environment: "test" }),
    [checks()],
  ],
  [
    true,
    "a call from a release tag's workflow alone",
    checks({ on: { workflow_call: {} } }, { environment: "test" }),
    [checks({ on: { push: { tags: ["v*"] } } })],
  ],
  [
    false,
    "a call from a release tag's workflow and a pull request's",
    checks({ on: { workflow_call: {} } }, { environment: "test" }),
    [checks({ on: { push: { tags: ["v*"] } } }), checks()],
  ],
  [
    false,
    "a call from a workflow that is called itself",
    checks({ on: { workflow_call: {} } }, { environment: "test" }),
    [checks({ on: { workflow_call: {} } })],
  ],
  [
    true,
    "a call from no workflow here",
    checks({ on: { workflow_call: {} } }, { environment: "test" }),
    [],
  ],
  [
    false,
    "a push and a pull request",
    checks({ on: { push: {}, pull_request: {} } }, { environment: "test" }),
  ],
]) {
  test(`a workflow with ${name} is ${allowed ? "allowed" : "refused"}`, () => {
    assert.equal(credentialProblems(text, callers).length === 0, allowed, text);
  });
}

test("no check on a pull request can hold a credential", () => {
  assert.notEqual(workflows.length, 0);
  for (const name of workflows) {
    assert.deepEqual(
      credentialProblems(read(`.github/workflows/${name}`), callersOf(name)),
      [],
      name,
    );
  }
});

const uses = (job) => (job.steps ?? []).flatMap(({ uses }) => uses ?? []);

test("every action a workflow uses is pinned by its commit, and every workflow a job calls is one of ours", () => {
  for (const name of workflows) {
    const { jobs } = parse(read(`.github/workflows/${name}`));
    for (const action of Object.values(jobs).flatMap(uses)) {
      assert.match(action, /^[\w./-]+@[0-9a-f]{40}$/, name);
    }
    // A workflow of ours, at the caller's own commit.
    for (const job of Object.values(jobs).filter((job) => job.uses)) {
      assert.match(job.uses, /^\.\/\.github\/workflows\/[\w-]+\.yml$/, name);
      assert.equal(job.steps, undefined, name);
    }
  }
});

const deployTest = () => parse(read(".github/workflows/deploy-test.yml"));
const runs = () =>
  deployTest().jobs.deploy.steps.flatMap(({ run }) => run ?? []);

test("main's deploy of the test deployment starts on a push to main, and again when a release ends (#248)", () => {
  const { on, jobs } = deployTest();

  // A release's deploy of the test deployment shares main's group, where it cancels a
  // deploy of main's that waits; and it leaves the release's build there. Main's newest
  // is deployed once more when the release ends: its last job starts this workflow on
  // main, whatever became of the jobs before it, once the release's own deploy of the
  // test deployment has run.
  assert.deepEqual(on, {
    push: { branches: ["main"] },
    workflow_dispatch: null,
  });
  const { jobs: releaseJobs } = release();
  const back = Object.entries(releaseJobs).filter(([, job]) =>
    job.steps?.some(({ run }) =>
      /\bgh workflow run deploy-test\.yml\b/.test(run),
    ),
  );
  assert.deepEqual(
    back.map(([name]) => name),
    ["test-deployment-back"],
  );
  const [[name, job]] = back;
  assert.deepEqual(
    new Set([job.needs].flat()),
    new Set(Object.keys(releaseJobs).filter((it) => it !== name)),
  );
  assert.equal(
    job.if,
    "${{ always() && needs.test-deployment.result != 'skipped' }}",
  );
  assert.deepEqual(job.permissions, { actions: "write" });
  assert.deepEqual(job.steps, [
    {
      env: { GH_TOKEN: "${{ github.token }}" },
      run: 'gh workflow run deploy-test.yml --repo "$GITHUB_REPOSITORY" --ref main',
    },
  ]);
  assert.deepEqual(Object.keys(jobs), [
    "build",
    "deploy",
    "deploy-role",
    "examples",
  ]);
  assert.equal(jobs.deploy.needs, "build");
});

const examplesRun = () => parse(read(".github/workflows/examples.yml"));
const steps = (job) =>
  job.steps.map(({ run, uses }) => run ?? uses.split("@")[0]);

/**
 * What a workflow's `${{ }}` expression comes to in a run: `github`, `inputs` and `matrix`
 * as GitHub gives them. It reads the operators the examples' workflow uses: `==`, `!=`,
 * `&&`, `||`, parentheses, `startsWith`, `format`, `fromJSON` and literals, whose `&&` and
 * `||` give an operand, as GitHub's do. Anything else fails.
 */
function judge(template, { github, inputs = {}, matrix = {} }) {
  const expression = /^\$\{\{\s*(.*?)\s*\}\}$/.exec(template)?.[1];
  assert.ok(expression, `not one expression: ${template}`);
  const words = expression
    .replace(/'[^']*'/g, "")
    .match(/[A-Za-z_][\w.-]*/g)
    ?.filter(
      (word) =>
        !/^(github|inputs|matrix)\.[\w-]+$|^(startsWith|format|fromJSON)$/.test(
          word,
        ),
    );
  assert.deepEqual(words ?? [], [], `cannot judge ${expression}`);
  const js = expression.replace(/([=!])=/g, "$1==");
  const startsWith = (text, start) =>
    String(text).toLowerCase().startsWith(String(start).toLowerCase());
  const format = (shape, ...values) =>
    shape.replace(/\{(\d+)\}/g, (_, at) => String(values[at]));
  return new Function(
    "github",
    "inputs",
    "matrix",
    "startsWith",
    "format",
    "fromJSON",
    `return (${js});`,
  )(github, inputs, matrix, startsWith, format, JSON.parse);
}

/**
 * The legs of a job of the examples' workflow in a run: one for each system its matrix
 * gives, each with the run's `github` and `inputs`.
 */
const legsOf = (job, run) =>
  judge(job.strategy.matrix.system, run).map((system) => ({
    ...run,
    matrix: { system },
  }));

/** Whether a leg of the examples' workflow runs the full list. */
const fullList = ({ github, inputs, matrix }) =>
  matrix.system === "linux" &&
  (github.event_name === "schedule" || inputs.list === "full");

/** The runs of the examples' workflow that `main` starts: after a deploy, by hand, every week. */
const MAIN_RUNS = [
  {
    event_name: "workflow_dispatch",
    inputs: { system: "linux", list: "subset" },
  },
  {
    event_name: "workflow_dispatch",
    inputs: { system: "macos", list: "subset" },
  },
  {
    event_name: "workflow_dispatch",
    inputs: { system: "all", list: "subset" },
  },
  {
    event_name: "workflow_dispatch",
    inputs: { system: "linux", list: "full" },
  },
  { event_name: "schedule", inputs: {} },
].map(({ event_name, inputs }, index) => ({
  github: { ref: "refs/heads/main", event_name, run_id: `${100 + index}` },
  inputs,
}));

/**
 * A release's call of the examples' workflow, which its tag's push started, in run `run`,
 * as release.yml calls it (the test of the release's examples holds it to that).
 */
const releaseCall = (run, tag = "v1.2.3") => ({
  github: { ref: `refs/tags/${tag}`, event_name: "push", run_id: run },
  inputs: { system: "all", list: "full" },
});

test("Deploy builds infra and the CDK package it synthesizes", () => {
  const builds = steps(deployTest().jobs.build).filter((step) =>
    /^pnpm .*\bbuild$/.test(step),
  );
  assert.ok(builds.length > 0);
  const filters = builds.flatMap((command) => {
    const match = /^pnpm --filter '?([^' ]+)'? (?:run )?build$/.exec(command);
    assert.ok(match, command);
    return ["--filter", match[1]];
  });
  const selected = JSON.parse(
    run("pnpm", ...filters, "list", "--json", "--depth", "-1"),
  );
  assert.deepEqual(selected.map(({ name }) => name).sort(), [
    "@zeroae/zae-tunnel-cdk",
    "@zeroae/zae-tunnel-infra",
  ]);
});

test("the Rust check keeps line tables and only the subset seeds the Examples cache", () => {
  const { rust } = parse(read(".github/workflows/checks.yml")).jobs;
  assert.equal(rust.env.CARGO_PROFILE_DEV_DEBUG, "line-tables-only");
  const cache = examplesRun().jobs.build.steps.find(({ uses }) =>
    uses?.startsWith("Swatinem/rust-cache@"),
  );
  assert.equal(cache.with.key, "examples-native");
  assert.equal(cache.with["save-if"], "${{ env.LIST == 'subset' }}");
});

test("every nextest partition runs from the workspace archive", () => {
  const { rust, "rust-tests": workers } = parse(
    read(".github/workflows/checks.yml"),
  ).jobs;
  const archive = rust.steps.find(({ id }) => id === "pack");
  assert.ok(
    archive.run
      .split("\n")
      .includes(
        "cargo nextest archive --workspace --locked --zstd-level 1 --archive-file rust-tests.tar.zst",
      ),
  );
  const upload = rust.steps.find(({ uses }) =>
    uses?.startsWith("actions/upload-artifact@"),
  );
  assert.equal(upload.with.path, "rust-tests.tar.zst");
  assert.equal(upload.with["if-no-files-found"], "error");
  const download = workers.steps.find(({ uses }) =>
    uses?.startsWith("actions/download-artifact@"),
  );
  assert.equal(download.with.name, upload.with.name);
  assert.equal(workers.needs, "rust");
  assert.deepEqual(workers.strategy.matrix.shard, [1, 2, 3, 4]);
  const execute = workers.steps.find(
    ({ run }) =>
      run ===
      'cargo-nextest nextest run --archive-file rust-tests.tar.zst --extract-to . --extract-overwrite --partition "$PARTITION"',
  );
  assert.equal(execute.env.PARTITION, "hash:${{ matrix.shard }}/4");
});

// A stand-in for `gh api`: it writes each call it is asked as "METHOD path" to
// $GH_CALLS, lists the artifacts of run 42 of zeroae/zae-tunnel and no other path,
// and gives the list through jq when asked for `--jq`, as gh does. A flag it does not
// know fails it.
const GH_API = `#!/usr/bin/env bash
set -euo pipefail
[ "$1" = api ] || { echo "the stand-in knows only gh api" >&2; exit 1; }
shift
method=GET path= filter=
while [ $# -gt 0 ]; do
  case "$1" in
    -X|--method) method=$2; shift 2 ;;
    -q|--jq) filter=$2; shift 2 ;;
    --paginate) shift ;;
    -*) echo "the stand-in does not know $1" >&2; exit 1 ;;
    *) path=$1; shift ;;
  esac
done
echo "$method $path" >> "$GH_CALLS"
case "$method $path" in
  "GET repos/zeroae/zae-tunnel/actions/runs/42/artifacts") answer=$GH_ARTIFACTS ;;
  "DELETE repos/zeroae/zae-tunnel/actions/artifacts/"*) exit 0 ;;
  *) echo "HTTP 404: Not Found ($path)" >&2; exit 1 ;;
esac
if [ -n "$filter" ]; then jq -r "$filter" <<<"$answer"; else echo "$answer"; fi
`;

test("each run deletes its Rust test archive once its workers are done, passed or failed, and nothing else (#254)", (t) => {
  const { jobs } = parse(read(".github/workflows/checks.yml"));
  // A run cancelled before its workers are done keeps the archive a day.
  const upload = jobs.rust.steps.find(({ uses }) =>
    uses?.startsWith("actions/upload-artifact@"),
  );
  assert.equal(upload.with.name, "rust-tests");
  assert.equal(upload.with["retention-days"], 1);

  // The one job that holds a permission of its own; every other job has the
  // workflow's `contents: read`.
  const holders = Object.entries(jobs).filter(([, job]) => job.permissions);
  assert.deepEqual(
    holders.map(([name]) => name),
    ["rust-tests-archive"],
  );
  const [[, job]] = holders;
  assert.deepEqual(job.permissions, { actions: "write" });
  assert.deepEqual(
    new Set([job.needs].flat()),
    new Set(["rust", "rust-tests"]),
  );
  // Whether the workers passed or not; which runs can delete is a table below.
  assert.match(job.if, /^\$\{\{ always\(\) && /);
  assert.equal(job.steps.length, 1);
  const [step] = job.steps;
  assert.deepEqual(step.env, { GH_TOKEN: "${{ github.token }}" });
  assert.equal(step.shell, "bash");

  // The step, run as GitHub runs a step whose shell is bash, against the stand-in.
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-archive-"));
  t.after(() => rmSync(folder, { recursive: true }));
  writeFileSync(join(folder, "gh"), GH_API, { mode: 0o755 });
  writeFileSync(join(folder, "step.sh"), step.run);
  const calls = join(folder, "calls");
  writeFileSync(calls, "");
  const artifacts = [
    "rust-tests",
    "rust-tests-2",
    "zae-tunnel-handbook",
    "dry-run-x86_64-unknown-linux-gnu",
    "old-rust-tests",
  ].map((name, index) => ({ id: 100 + index, name }));
  const done = spawnSync(
    "bash",
    ["--noprofile", "--norc", "-eo", "pipefail", join(folder, "step.sh")],
    {
      cwd: folder,
      encoding: "utf8",
      env: {
        PATH: `${folder}:${process.env.PATH}`,
        GH_CALLS: calls,
        GH_ARTIFACTS: JSON.stringify({ total_count: 5, artifacts }),
        GH_TOKEN: "a token",
        GITHUB_REPOSITORY: "zeroae/zae-tunnel",
        GITHUB_RUN_ID: "42",
      },
    },
  );
  assert.equal(done.status, 0, done.stdout + done.stderr);
  assert.deepEqual(readFileSync(calls, "utf8").trim().split("\n"), [
    "GET repos/zeroae/zae-tunnel/actions/runs/42/artifacts",
    "DELETE repos/zeroae/zae-tunnel/actions/artifacts/100",
    "DELETE repos/zeroae/zae-tunnel/actions/artifacts/101",
  ]);

  // A list that fails fails the step, rather than deleting nothing in silence.
  const refused = spawnSync(
    "bash",
    ["--noprofile", "--norc", "-eo", "pipefail", join(folder, "step.sh")],
    {
      cwd: folder,
      encoding: "utf8",
      env: {
        PATH: `${folder}:${process.env.PATH}`,
        GH_CALLS: calls,
        GH_ARTIFACTS: "{}",
        GITHUB_REPOSITORY: "zeroae/zae-tunnel",
        GITHUB_RUN_ID: "43",
      },
    },
  );
  assert.notEqual(refused.status, 0);
});

// A pull request from a fork, now that the repository is public, gets a read-only token
// whatever a job asks for, so its run cannot delete its archive and keeps it its one day.
for (const [deletes, name, github] of [
  [true, "a push to main", { event_name: "push" }],
  [true, "a release's call on its tag", { event_name: "push" }],
  [
    true,
    "a pull request from a branch of the repository",
    {
      event_name: "pull_request",
      repository: "zeroae/zae-tunnel",
      event: {
        pull_request: { head: { repo: { full_name: "zeroae/zae-tunnel" } } },
      },
    },
  ],
  [
    false,
    "a pull request from a fork",
    {
      event_name: "pull_request",
      repository: "zeroae/zae-tunnel",
      event: {
        pull_request: { head: { repo: { full_name: "someone/zae-tunnel" } } },
      },
    },
  ],
]) {
  test(`${name} ${deletes ? "deletes" : "leaves"} its Rust test archive (#254)`, () => {
    const job = parse(read(".github/workflows/checks.yml")).jobs[
      "rust-tests-archive"
    ];
    assert.equal(evaluate(job.if, { github }), deletes);
  });
}

test("after each deploy, the deploy starts the examples' own workflow, and holds no token for AWS to do it", () => {
  const { examples } = deployTest().jobs;

  assert.equal(examples.needs, "deploy");
  assert.deepEqual(examples.permissions, { actions: "write" });
  assert.deepEqual(examples.steps, [
    {
      env: { GH_TOKEN: "${{ github.token }}" },
      run: 'gh workflow run examples.yml --repo "$GITHUB_REPOSITORY" --ref main -f system=linux',
    },
  ]);
});

test("the examples' run is started by hand or by the deploy, on Linux, Windows or macOS or all three at once, or every week, one run of a system at a time", () => {
  const { on, permissions, concurrency, defaults, env, jobs } = examplesRun();

  // A run started by the deploy's GitHub token: of all events, only this one starts
  // another workflow. And the full list's, every week, and a release's calls.
  assert.deepEqual(Object.keys(on), [
    "workflow_dispatch",
    "schedule",
    "workflow_call",
  ]);
  const { system, list } = on.workflow_dispatch.inputs;
  assert.deepEqual(system.options, ["linux", "windows", "macos", "all"]);
  assert.equal(system.default, "linux");
  assert.deepEqual(list.options, ["subset", "full"]);
  assert.equal(list.default, "subset");
  assert.equal(on.schedule.length, 1);
  // A day of the week, once a week.
  assert.match(on.schedule[0].cron, /^\d+ \d+ \* \* [0-6]$/);
  assert.equal(env?.LIST, undefined);
  // The systems each job runs on: the one asked for, or all three at once. A scheduled
  // run has no inputs: it runs the full list, on Linux. The full list runs on Linux
  // alone, and beside it, with all three, Windows and macOS run the short subset.
  const runs = MAIN_RUNS.flatMap((run) => legsOf(jobs.build, run));
  for (const job of [jobs.build, jobs.run]) {
    assert.deepEqual(job.strategy.matrix, jobs.build.strategy.matrix);
    assert.deepEqual(
      MAIN_RUNS.flatMap((run) => legsOf(job, run)),
      runs,
    );
    for (const leg of runs) {
      assert.equal(
        judge(job.env.LIST, leg),
        fullList(leg) ? "full" : "subset",
        JSON.stringify(leg),
      );
      assert.equal(
        judge(job["runs-on"], leg),
        leg.matrix.system === "linux"
          ? "ubuntu-latest"
          : `${leg.matrix.system}-latest`,
      );
    }
  }
  assert.deepEqual(
    MAIN_RUNS.map((run) =>
      legsOf(jobs.build, run).map(({ matrix }) => matrix.system),
    ),
    [["linux"], ["macos"], ["linux", "windows", "macos"], ["linux"], ["linux"]],
  );
  // Before anything is built for a run that cannot be: the full list on Windows or
  // macOS alone.
  const linuxAlone = jobs.build.steps[0];
  assert.equal(
    linuxAlone.if,
    "inputs.list == 'full' && (inputs.system == 'windows' || inputs.system == 'macos')",
  );
  assert.match(linuxAlone.run, /exit 1/);
  // The full list's job takes as long as a run of it can, which scripts/examples.test.mjs
  // holds to every check's own time, the give-way and the setup and teardown, with
  // minutes to spare. A tunnel older than the job is one that a run left. The short
  // subset has 30, for the browser example's 100 MB each way and its Chromium.
  const minutesOf = (leg) => judge(jobs.run["timeout-minutes"], leg);
  const full = minutesOf(legsOf(jobs.run, MAIN_RUNS.at(-1))[0]);
  for (const leg of MAIN_RUNS.flatMap((run) => legsOf(jobs.run, run)))
    assert.equal(
      minutesOf(leg),
      fullList(leg) ? full : 30,
      JSON.stringify(leg),
    );
  assert.equal(LONGEST_RUN, Number(full) * 60_000);
  assert.deepEqual(permissions, { contents: "read" });
  // Main's runs of a system, one at a time, since they share its test user: one that
  // waits gives way to a newer one; none that runs is cut off. Runs of different systems
  // go at once, as do the builds. A branch's build runs by itself.
  assert.equal(concurrency, undefined);
  assert.equal(jobs.build.concurrency, undefined);
  const group = jobs.run.concurrency;
  assert.equal(group["cancel-in-progress"], false);
  for (const leg of MAIN_RUNS.flatMap((run) => legsOf(jobs.run, run)))
    assert.equal(
      judge(group.group, leg),
      `examples-${leg.matrix.system}`,
      JSON.stringify(leg),
    );
  assert.equal(defaults.run.shell, "bash");
  assert.deepEqual(Object.keys(jobs), ["build", "run"]);
});

test("the examples' run builds with no token, and holds AWS's credentials only for what was built", () => {
  const { build, run } = examplesRun().jobs;

  assert.equal(build.permissions, undefined);
  assert.doesNotMatch(
    JSON.stringify(build),
    /\bsecrets\b|configure-aws-credentials|id-token/i,
  );
  assert.equal(run.needs, "build");
  assert.equal(
    run.if,
    "github.ref == 'refs/heads/main' || startsWith(github.ref, 'refs/tags/v')",
  );
  assert.deepEqual(run.permissions, { contents: "read", "id-token": "write" });
  // With an environment its token's subject is not the one the role lets in.
  assert.equal(run.environment, undefined);
  // It runs the programs that were built, and builds and installs nothing itself.
  assert.doesNotMatch(
    JSON.stringify(run),
    /\b(cargo|pnpm|npm|rustup)\b|install-rust/,
  );
  assert.equal(
    steps(run).at(-1),
    [
      "options=()",
      'if [[ "$LIST" == full ]]; then options+=(--full); fi',
      'if [[ "$RELEASE" == true ]]; then options+=(--release); fi',
      'node scripts/examples/run.mjs "${options[@]}" "$RUNNER_TEMP/examples"',
      "",
    ].join("\n"),
  );
  const download = run.steps.find(({ uses }) =>
    uses?.startsWith("actions/download-artifact@"),
  ).with;
  assert.equal(download.path, "${{ runner.temp }}/examples");
  // With the run's own role, and not the one that deploys.
  const signIn = run.steps.find(({ uses }) =>
    uses?.startsWith("aws-actions/configure-aws-credentials@"),
  ).with;
  assert.equal(signIn["role-to-assume"], "${{ steps.role.outputs.arn }}");
});

test("the run's AWS credentials last as long as its job, and no longer", () => {
  const { run } = examplesRun().jobs;
  const signIn = run.steps.find(({ uses }) =>
    uses?.startsWith("aws-actions/configure-aws-credentials@"),
  ).with;

  // A release's run calls AWS after it has given way, which may take longer than the
  // hour a role's session has by default. The role allows the longest job: 266 minutes,
  // the release's full list (infra/test/deployments.test.mjs holds the role to it).
  const runs = [...MAIN_RUNS, releaseCall("201")].flatMap((each) =>
    legsOf(run, each),
  );
  const minutes = runs.map((each) => judge(run["timeout-minutes"], each));
  for (const [index, each] of runs.entries())
    assert.equal(
      judge(signIn["role-duration-seconds"], each),
      minutes[index] * 60,
      JSON.stringify(each),
    );
  assert.equal(Math.max(...minutes), 266);
});

test("the full list installs no browser, since none of its checks opens one", () => {
  const chromium = examplesRun().jobs.run.steps.find(({ run }) =>
    run?.includes("chromium-headless-shell"),
  );
  assert.equal(chromium.if, "env.LIST != 'full'");
});

test("the run's role is the test deployment's examples role, in the deploy role's account, and the account's id is masked", () => {
  const step = examplesRun().jobs.run.steps.find(({ id }) => id === "role");
  const output = mkdtempSync(join(tmpdir(), "zae-tunnel-role-"));
  const file = join(output, "output");
  writeFileSync(file, "");
  const bash = spawnSync("bash", ["-eo", "pipefail", "-c", step.run], {
    env: {
      PATH: process.env.PATH,
      GITHUB_OUTPUT: file,
      ROLE: "arn:aws:iam::123456789012:role/PowerUserPB-zae-tunnel-github-actions-deploy",
    },
    encoding: "utf8",
  });
  const written = readFileSync(file, "utf8");
  rmSync(output, { recursive: true });

  assert.equal(bash.status, 0, bash.stderr);
  assert.equal(bash.stdout, "::add-mask::123456789012\n");
  assert.equal(
    written,
    "arn=arn:aws:iam::123456789012:role/PowerUserPB-zae-tunnel-test-examples-us-east-1\n",
  );
});

test("the deploy holds what signing in to AWS needs and no more, and no stored key", () => {
  const { permissions, jobs } = deployTest();

  assert.deepEqual(permissions, { contents: "read" });
  // Only the job that signs in may ask for GitHub's token.
  assert.equal(jobs.build.permissions, undefined);
  assert.deepEqual(jobs.deploy.permissions, {
    contents: "read",
    "id-token": "write",
  });
  // With an environment the job's token is not the one the role lets in.
  assert.equal(jobs.deploy.environment, undefined);
  const text = JSON.stringify(deployTest());
  assert.doesNotMatch(text, /aws-(access|secret)/i);
  // The role's ARN holds the account's id, and only a secret is masked in the log.
  // A variable shows there before the sign-in masks anything.
  const allowed = /\bsecrets\.AWS_DEPLOY_ROLE_ARN\b/g;
  assert.deepEqual(
    new Set(text.match(allowed)),
    new Set(["secrets.AWS_DEPLOY_ROLE_ARN"]),
  );
  // However else one is written: in brackets, with spaces or inherited.
  assert.doesNotMatch(text.replace(allowed, ""), /\b(secrets|vars)\b/i);
  // The account's id is in the role's ARN.
  assert.doesNotMatch(text, /\d{12}:|arn:aws/);
});

test("the job that signs in to AWS builds nothing and runs no dependency's install script", () => {
  const { jobs } = deployTest();

  // The whole list, so that a step more is a decision.
  assert.deepEqual(
    jobs.deploy.steps
      .map(({ run, uses }) => run ?? uses.split("@")[0])
      .slice(1),
    [
      "actions/checkout",
      "pnpm/action-setup",
      "actions/setup-node",
      "pnpm install --frozen-lockfile --ignore-scripts --filter ./infra",
      "actions/download-artifact",
      // Before it has AWS to lose.
      'node infra/check-assembly.ts "$RUNNER_TEMP/build/infra/cdk.out"',
      "aws-actions/configure-aws-credentials",
      ...runs().slice(3),
    ],
  );
  assert.equal(runs().length, 5);
  assert.doesNotMatch(
    JSON.stringify(jobs.build),
    /\bsecrets\b|configure-aws-credentials|id-token/i,
  );
});

test("what the build hands to the deploy stays out of the checkout", () => {
  const { jobs } = deployTest();
  const step = (job, action) =>
    job.steps.find(({ uses }) =>
      uses?.startsWith(`actions/${action}-artifact@`),
    ).with;
  const up = step(jobs.build, "upload");
  const down = step(jobs.deploy, "download");

  assert.equal(down.name, up.name);
  assert.equal(up["if-no-files-found"], "error");
  // In the checkout it could take the place of the programs that run there.
  assert.equal(down.path, "${{ runner.temp }}/build");
});

test("one deploy runs at a time, and none is cancelled", () => {
  const { concurrency } = deployTest();

  assert.equal(concurrency["cancel-in-progress"], false);
  // One group, whatever the run.
  assert.match(concurrency.group, /^[a-z-]+$/);
});

test("the deploy is of the test deployment only, by the CDK app's own CLI, from what was built", () => {
  const deploys = runs().filter((run) => /\bcdk\b.*\bdeploy\b/.test(run));

  assert.equal(deploys.length, 1);
  // Not `pnpm run`, which installs what is missing with its scripts.
  assert.match(
    deploys[0],
    /^infra\/node_modules\/\.bin\/cdk deploy zae-tunnel-test --app "\$RUNNER_TEMP\/build\/infra\/cdk\.out" --require-approval never --outputs-file \S+$/,
  );
});

test("the run fails when a step fails, and when the live broker does not show the build", () => {
  const { jobs } = deployTest();

  for (const step of Object.values(jobs).flatMap((job) => [
    job,
    ...job.steps,
  ])) {
    assert.equal(step["continue-on-error"], undefined);
    // But the step that says why the deploy role's check could not sign in, which runs
    // only once the job has failed, and fails too (#275).
    if (step.if !== "failure() && steps.sign-in.outcome == 'failure'")
      assert.equal(step.if, undefined);
    assert.doesNotMatch(step.run ?? "", /\|/, step.run);
  }
  assert.match(
    runs().at(-1),
    /^node infra\/check-build\.ts \S+ zae-tunnel-test "\$RUNNER_TEMP\/build\/packages\/zae-tunnel-cdk\/dist\/broker\.zip"$/,
  );
});

test("with the role's secret unset the deploy fails before it signs in", () => {
  const { jobs } = deployTest();
  const [first] = jobs.deploy.steps;
  const role = "${{ secrets.AWS_DEPLOY_ROLE_ARN }}";
  const signIn = jobs.deploy.steps.find(({ uses }) =>
    uses?.startsWith("aws-actions/configure-aws-credentials@"),
  );

  assert.deepEqual(first.env, { ROLE: role });
  assert.equal(signIn.with["role-to-assume"], role);
  const bash = (ROLE) =>
    spawnSync("bash", ["-eo", "pipefail", "-c", first.run], {
      env: { PATH: process.env.PATH, ROLE },
      encoding: "utf8",
    });
  const unset = bash("");
  assert.equal(unset.status, 1);
  assert.match(unset.stdout, /^::error::.*AWS_DEPLOY_ROLE_ARN/);
  assert.equal(bash("a role").status, 0);
});

test("a pull request runs the Python package's tests", () => {
  const { on, jobs } = parse(read(".github/workflows/checks.yml"));

  assert.ok("pull_request" in on);
  const steps = Object.values(jobs).flatMap((job) =>
    (job.steps ?? []).flatMap(({ run }) => run ?? []),
  );
  assert.ok(steps.includes("scripts/test-python.sh"), "no job runs them");
});

test("every pull request builds the handbook strictly and keeps the built site", () => {
  const checks = parse(read(".github/workflows/checks.yml"));
  // A path filter would skip a change outside docs/ that a page depends on (ADR-0001-008).
  assert.deepEqual(checks.on.pull_request, null);
  assert.deepEqual(checks.permissions, { contents: "read" });

  const { handbook } = checks.jobs;
  assert.ok(handbook, "no job builds the handbook");
  assert.equal(handbook.if, undefined);
  assert.equal(handbook.permissions, undefined);
  // On the runner the other Linux checks use.
  assert.equal(handbook["runs-on"], "ubuntu-latest");

  const steps = handbook.steps;
  const build = steps.findIndex(
    ({ run }) => run === "scripts/build-handbook.sh",
  );
  assert.notEqual(build, -1, "the job does not run scripts/build-handbook.sh");
  assert.match(
    read("scripts/build-handbook.sh"),
    /-m mkdocs build --strict\b.*\n.*--site-dir "\$root\/target\/handbook\/site"/,
  );
  // MkDocs only notes a link into a folder the site leaves out; the hook makes the
  // strict build fail on it, and a hook that mkdocs.yml stops naming does nothing.
  // MkDocs takes a hook's path from mkdocs.yml's folder, the repository's root.
  const { hooks } = parse(read("mkdocs.yml"));
  assert.ok(
    Array.isArray(hooks) &&
      hooks.some(
        (hook) =>
          typeof hook === "string" &&
          resolve(root, hook) === join(root, "scripts/handbook_hooks.py"),
      ),
    "mkdocs.yml names no hook scripts/handbook_hooks.py",
  );

  const kept = steps.findIndex(({ uses }) =>
    uses?.startsWith("actions/upload-artifact@"),
  );
  assert.ok(kept > build, "the job keeps no built site after the build");
  assert.deepEqual(steps[kept].with, {
    name: "zae-tunnel-handbook",
    path: "target/handbook/site/",
    "if-no-files-found": "error",
  });
});

test("every pull request runs the versioning script on a branch it throws away, and pushes nothing", () => {
  const { handbook } = parse(read(".github/workflows/checks.yml")).jobs;
  const steps = handbook.steps;
  const build = steps.findIndex(
    ({ run }) => run === "scripts/build-handbook.sh",
  );
  const versions = steps.findIndex(
    ({ run }) => run === "scripts/test-handbook-versions.sh",
  );
  assert.ok(versions > build, "the job does not run the versioning's test");
  // The test pushes only to a repository of its own (#190, decision 28).
  assert.match(
    read("scripts/test-handbook-versions.sh"),
    /"\$venv\/bin\/python" "\$root\/scripts\/test_version_handbook\.py"\n$/,
  );
  // With no credential kept, the job cannot push to the repository.
  const checkout = steps.find(({ uses }) =>
    uses?.startsWith("actions/checkout@"),
  );
  assert.equal(checkout.with["persist-credentials"], false);
  assert.ok(
    !JSON.stringify(steps).includes("gh-pages"),
    "a step names gh-pages",
  );
});

const archive = () => parse(read(".github/workflows/handbook.yml"));

test("a release or a push to main archives a handbook, and only its job writes to gh-pages", () => {
  const { on, permissions, concurrency, jobs } = archive();
  // A release calls it, last (#190, decision 25), and a push to main starts it, for
  // main's handbook as dev (ADR-0001-009).
  assert.deepEqual(Object.keys(on), ["workflow_call", "push"]);
  assert.deepEqual(on.workflow_call.inputs.version, {
    description: "The release's version, without the leading v.",
    required: true,
    type: "string",
  });
  assert.deepEqual(on.push, { branches: ["main"] });
  for (const caller of callersOf("handbook.yml")) {
    assert.deepEqual(parse(caller).on, { push: { tags: ["v*"] } }, caller);
  }
  assert.deepEqual(permissions, { contents: "read" });
  // A group for each ref: GitHub cancels a pending run of a group when another queues,
  // so the release between two others would lose its handbook unseen if two tags
  // shared one, while on main the next push replaces what a cancelled run would add.
  assert.deepEqual(concurrency, {
    group: "handbook-${{ github.ref }}",
    "cancel-in-progress": false,
  });

  const writers = Object.entries(jobs).filter(
    ([, job]) => job.permissions?.contents === "write",
  );
  assert.deepEqual(
    writers.map(([name]) => name),
    ["push"],
  );
  assert.equal(jobs.archive.permissions, undefined);
  const runs = jobs.archive.steps.flatMap(({ run }) => run ?? []);
  assert.deepEqual(runs.slice(1), [
    "scripts/build-handbook.sh",
    [
      "git config user.name 'github-actions[bot]'",
      "git config user.email '41898282+github-actions[bot]@users.noreply.github.com'",
      'PATH="$PWD/target/handbook/venv/bin:$PATH" python scripts/version_handbook.py "$VERSION"',
      'git bundle create "$RUNNER_TEMP/gh-pages.bundle" gh-pages',
      "",
    ].join("\n"),
  ]);
  const added = jobs.archive.steps.find(({ run }) => run === runs[2]);
  // A push to main gives no version, and main's handbook is archived as dev.
  assert.deepEqual(added.env, { VERSION: "${{ inputs.version || 'dev' }}" });
  // On a checkout of the release or of main, with every branch, as the throwaway test's clones
  // are (scripts/test_version_handbook.py).
  const [checkout] = jobs.archive.steps;
  assert.match(checkout.uses, /^actions\/checkout@/);
  assert.deepEqual(checkout.with, {
    "fetch-depth": 0,
    "persist-credentials": false,
  });
  const bundle = jobs.archive.steps.find(({ uses }) =>
    uses?.startsWith("actions/upload-artifact@"),
  );
  assert.deepEqual(bundle.with, {
    name: "handbook-gh-pages",
    path: "${{ runner.temp }}/gh-pages.bundle",
    "if-no-files-found": "error",
  });

  // The token that may write is in a job of its own, which runs none of the
  // checkout's code and none of the packages the build installs: it takes the new
  // gh-pages from the archive's job as a bundle, and clones it, which keeps its
  // SHA-256 object names. It pushes the branch by its full name, never a tag of
  // that name.
  const { push } = jobs;
  assert.equal(push.needs, "archive");
  assert.deepEqual(
    push.steps.map(({ uses }) => uses?.split("@")[0]),
    ["actions/download-artifact", undefined],
  );
  assert.deepEqual(push.steps[0].with, {
    name: "handbook-gh-pages",
    path: "${{ runner.temp }}/bundle",
  });
  assert.deepEqual(push.steps[1].env, {
    GH_TOKEN: "${{ github.token }}",
    REPOSITORY: "${{ github.repository }}",
  });
  assert.equal(
    push.steps[1].run,
    [
      'git clone --quiet --bare "$RUNNER_TEMP/bundle/gh-pages.bundle" "$RUNNER_TEMP/push"',
      'cd "$RUNNER_TEMP/push"',
      "export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=http.extraheader",
      `GIT_CONFIG_VALUE_0="AUTHORIZATION: basic $(printf 'x-access-token:%s' "$GH_TOKEN" | base64 -w0)"`,
      "export GIT_CONFIG_VALUE_0",
      'git push "https://github.com/$REPOSITORY" refs/heads/gh-pages:refs/heads/gh-pages || {',
      '  echo "::error::gh-pages moved since the archive job read it: run the archive job again, not only the failed jobs."',
      "  exit 1",
      "}",
      "",
    ].join("\n"),
  );
  const withToken = Object.values(jobs)
    .flatMap(({ steps }) => steps ?? [])
    .filter((step) => JSON.stringify(step).includes("github.token"));
  assert.deepEqual(withToken, [push.steps[1]]);

  // No other workflow runs the script or names the branch.
  for (const name of workflows.filter((name) => name !== "handbook.yml")) {
    const text = read(`.github/workflows/${name}`);
    assert.ok(!/version_handbook|gh-pages/.test(text), name);
  }
});

test("no workflow deploys to GitHub Pages, and none asks for pages: write", () => {
  // Pages serves the gh-pages branch itself, which the archive's push job writes, so
  // no workflow hands it anything: a deployment's version was the workflow's commit,
  // and a release's tag, a commit main had already deployed, was served as main's
  // (#273; ADR-0001-009, decision 5).
  const found = [];
  for (const name of workflows) {
    const { permissions, jobs } = parse(read(`.github/workflows/${name}`));
    if (permissions?.pages) found.push(`${name}: pages: ${permissions.pages}`);
    for (const [jobName, job] of Object.entries(jobs)) {
      if (job.permissions?.pages)
        found.push(`${name}: ${jobName}: pages: ${job.permissions.pages}`);
      const environment = job.environment?.name ?? job.environment;
      if (environment === "github-pages")
        found.push(`${name}: ${jobName}: environment github-pages`);
      for (const step of job.steps ?? []) {
        if (/^actions\/[\w-]*pages[\w-]*@/.test(step.uses ?? ""))
          found.push(`${name}: ${jobName}: ${step.uses.split("@")[0]}`);
      }
    }
  }
  assert.deepEqual(found, []);
});

test("the examples' run has the Python package that the build made, and runs its example", () => {
  const { build } = examplesRun().jobs;
  const built = steps(build);
  const python = built.indexOf("scripts/build-python.sh target/release/python");
  const tar = built.findIndex((step) => /\btar -cf examples\.tar\b/.test(step));

  assert.notEqual(python, -1);
  assert.ok(python < tar);
  // Every step from the wheel to the last bundle is optional for the full list.
  for (const step of build.steps.slice(python, tar)) {
    assert.ok(step.if, step.run ?? step.uses);
  }
  assert.equal(build.steps[python].if, "env.LIST != 'full'");
  const script = read("scripts/examples/run.mjs");
  assert.match(script, /"\.\.\/\.\.\/examples\/python\/example\.py"/);
  assert.match(script, /PYTHONPATH: join\(folder, "python"\)/);
});

test("the Python package takes its version, licence, author, description and links from its crate", () => {
  const project = read("crates/zae-tunnel-python/pyproject.toml");
  const [, table] = /^\[project\]\n([\s\S]*?)^\[/m.exec(project);
  const [, dynamic] = /^dynamic = \[(.*)\]$/m.exec(table);

  for (const key of ["version", "description", "license", "authors", "urls"]) {
    assert.doesNotMatch(table, new RegExp(`^${key} =`, "m"), key);
    assert.match(dynamic, new RegExp(`"${key}"`), key);
  }
});

test("the examples archive contains the programs each list runs", (t) => {
  const archive = steps(examplesRun().jobs.build).find((step) =>
    step.includes("tar -cf examples.tar"),
  );
  const work = mkdtempSync(join(tmpdir(), "zae-examples-archive-"));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  const native = [
    "zae-tunnel",
    "zae-tunnel-test-app",
    "zae-tunnel-rust-example",
  ];
  const packages = ["node-example", "browser-example", "python"];

  for (const [list, system] of [
    ["full", "Linux"],
    ["subset", "Linux"],
    ["subset", "Windows"],
    ["subset", "macOS"],
  ]) {
    const cwd = join(work, list, system);
    const release = join(cwd, "target", "release");
    mkdirSync(release, { recursive: true });
    const files = native.map((name) =>
      system === "Windows" ? `${name}.exe` : name,
    );
    for (const name of files) writeFileSync(join(release, name), "");
    if (list === "subset") {
      for (const name of packages) mkdirSync(join(release, name));
    }
    execFileSync("bash", ["-eo", "pipefail", "-c", archive], {
      cwd,
      env: { ...process.env, LIST: list, RUNNER_OS: system },
    });
    const members = execFileSync("tar", ["-tf", "examples.tar"], {
      cwd: release,
      encoding: "utf8",
    })
      .trim()
      .split(/\r?\n/);
    assert.deepEqual(
      members,
      list === "full"
        ? files
        : [...files, ...packages.map((name) => `${name}/`)],
    );
  }
});

// The release (#91): a `v*` tag of the declared version releases everything at it.
const release = () => parse(read(".github/workflows/release.yml"));

// The jobs that a job of a workflow waits for, however far back.
function before(jobs, name) {
  const needs = [jobs[name].needs ?? []].flat();
  return new Set([
    ...needs,
    ...needs.flatMap((need) => [...before(jobs, need)]),
  ]);
}

test("a v* tag of the declared version starts the release, and another tag stops it", (t) => {
  const { on, jobs } = release();
  assert.deepEqual(on, { push: { tags: ["v*"] } });

  const step = jobs.version.steps.find(({ run }) =>
    run?.startsWith("scripts/ci/release-version.sh"),
  );
  assert.equal(step.run, 'scripts/ci/release-version.sh "$GITHUB_REF_NAME"');
  assert.equal(
    jobs.version.outputs.version,
    "${{ steps.version.outputs.version }}",
  );
  assert.equal(step.id, "version");
  // Nothing starts before the tag is checked.
  for (const name of Object.keys(jobs).filter((name) => name !== "version")) {
    assert.ok(before(jobs, name).has("version"), name);
  }

  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-release-version-"));
  t.after(() => rmSync(folder, { recursive: true }));
  const check = (tag) => {
    const output = join(folder, "output");
    writeFileSync(output, "");
    const bash = spawnSync(join(root, "scripts/ci/release-version.sh"), [tag], {
      cwd: root,
      env: { PATH: process.env.PATH, GITHUB_OUTPUT: output },
      encoding: "utf8",
    });
    return { ...bash, written: readFileSync(output, "utf8") };
  };
  const matching = check(`v${declaredVersion}`);
  assert.equal(matching.status, 0, matching.stderr);
  assert.equal(matching.written, `version=${declaredVersion}\n`);
  for (const tag of [
    "v9.9.9",
    declaredVersion,
    `v${declaredVersion}-rc.1`,
    `v${declaredVersion}.1`,
    `vv${declaredVersion}`,
  ]) {
    const mismatch = check(tag);
    assert.equal(mismatch.status, 1, tag);
    assert.match(
      mismatch.stdout,
      new RegExp(
        `^::error::.*${tag.replaceAll(".", "\\.")}.*${declaredVersion.replaceAll(".", "\\.")}`,
      ),
    );
    assert.equal(mismatch.written, "", tag);
  }
});

// scripts/release-agent-floor.test.mjs tests the check itself.
test("a release stops before anything is built when the construct's lowest agent version at an outside issuer is not the first release whose agent reads the standard path (#389)", () => {
  const { jobs } = release();
  const steps = jobs.version.steps;
  const at = steps.findIndex(
    ({ run }) => run === "node scripts/ci/release-agent-floor.mjs",
  );
  assert.ok(at >= 0, "the version job runs no check of the agent's floor");
  // On a Node that runs it, set up before it: the runner's own may be older.
  const node = steps.findIndex(({ uses }) =>
    uses?.startsWith("actions/setup-node@"),
  );
  assert.ok(node >= 0 && node < at, "no Node is set up before the check");
  assert.equal(steps[node].with?.["node-version"], 26);
  // The job that every other waits for, as the test of the tag above holds.
  for (const name of Object.keys(jobs).filter((name) => name !== "version")) {
    assert.ok(before(jobs, name).has("version"), name);
  }
});

test("a pre-release named other than -alpha.N, -beta.N or -rc.N stops the release before anything is built (#257, decision 10)", (t) => {
  // A copy of the check in a repository whose Cargo.toml declares each version, since
  // the tree declares one that is not a pre-release.
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-release-prerelease-"));
  t.after(() => rmSync(folder, { recursive: true }));
  mkdirSync(join(folder, "scripts/ci"), { recursive: true });
  copyFileSync(
    join(root, "scripts/ci/release-version.sh"),
    join(folder, "scripts/ci/release-version.sh"),
  );
  const check = (version) => {
    writeFileSync(join(folder, "Cargo.toml"), `version = "${version}"\n`);
    const output = join(folder, "output");
    writeFileSync(output, "");
    const bash = spawnSync(
      "bash",
      [join(folder, "scripts/ci/release-version.sh"), `v${version}`],
      {
        env: { PATH: process.env.PATH, GITHUB_OUTPUT: output },
        encoding: "utf8",
      },
    );
    return { ...bash, written: readFileSync(output, "utf8") };
  };
  // What semantic versioning and Python's version scheme both read as a pre-release.
  for (const version of [
    "1.2.3",
    "1.2.3-alpha.1",
    "1.2.3-beta.2",
    "1.2.3-rc.1",
    "1.2.3-rc.10",
    "0.1.0-alpha.0",
  ]) {
    const taken = check(version);
    assert.equal(taken.status, 0, `${version}: ${taken.stdout}${taken.stderr}`);
    assert.equal(taken.written, `version=${version}\n`);
  }
  for (const version of [
    "1.2.3-pre.1",
    "1.2.3-rc1",
    "1.2.3-rc",
    "1.2.3-RC.1",
    "1.2.3-alpha.1.2",
    "1.2.3-dev.1",
    "1.2.3+build.1",
    "1.2.3-rc.1+build.1",
    "1.2",
    "01.2.3",
  ]) {
    const refused = check(version);
    assert.equal(refused.status, 1, version);
    assert.match(
      refused.stdout,
      new RegExp(
        `^::error::.*${version.replaceAll(".", "\\.").replaceAll("+", "\\+")}.*-alpha\\.N, -beta\\.N or -rc\\.N`,
      ),
    );
    assert.equal(refused.written, "", version);
  }
});

const releaseBuild = () => parse(read(".github/workflows/release-build.yml"));
// The platforms of the program and the wheel (spec #51, decision 79).
const PLATFORMS = [
  "x86_64-unknown-linux-gnu",
  "aarch64-unknown-linux-gnu",
  "aarch64-apple-darwin",
  "x86_64-pc-windows-msvc",
];

test("the release builds the program and the Python wheel for four platforms, and the npm packages with the broker's Lambda built for arm64", () => {
  const { build } = release().jobs;
  assert.equal(build.uses, "./.github/workflows/release-build.yml");
  assert.equal(build.needs, "version");
  assert.equal(build.with.call, "release");
  assert.deepEqual(JSON.parse(build.with.targets), PLATFORMS);

  const { on, permissions, jobs } = releaseBuild();
  assert.deepEqual(Object.keys(on), ["workflow_call"]);
  assert.deepEqual(Object.keys(on.workflow_call.inputs), ["call", "targets"]);
  assert.deepEqual(permissions, { contents: "read" });

  // Each platform on a machine of its own kind, which builds for itself.
  const { program, packages } = jobs;
  assert.equal(
    program.strategy.matrix.target,
    "${{ fromJSON(inputs.targets) }}",
  );
  assert.equal(program.strategy["fail-fast"], false);
  assert.deepEqual(
    PLATFORMS.map((target) =>
      evaluate(program["runs-on"], { matrix: { target } }),
    ),
    ["ubuntu-latest", "ubuntu-24.04-arm", "macos-latest", "windows-latest"],
  );
  const built = program.steps.find(({ run }) =>
    run?.startsWith("scripts/ci/release-program.sh"),
  );
  assert.equal(
    built.run,
    'scripts/ci/release-program.sh "$TARGET" "$RUNNER_TEMP/release"',
  );
  assert.deepEqual(built.env, { TARGET: "${{ matrix.target }}" });
  const kept = (job) =>
    job.steps
      .filter(({ uses }) => uses?.startsWith("actions/upload-artifact@"))
      .map((step) => step.with);
  assert.deepEqual(kept(program), [
    {
      name: "${{ inputs.call }}-program-${{ matrix.target }}",
      path: "${{ runner.temp }}/release/",
      "if-no-files-found": "error",
    },
  ]);

  // The two npm packages, packed with the declared version, and the assembly of both
  // deployments from the same build of the broker's Lambda, on arm64 Linux, which builds
  // it for itself (packages/zae-tunnel-cdk/build-lambda.mjs), with the deploy role's
  // stack, which the release checks (#275).
  assert.equal(packages["runs-on"], "ubuntu-24.04-arm");
  const runs = packages.steps.flatMap(({ run }) => run ?? []);
  const synth = runs.indexOf(
    "pnpm --filter ./infra run cdk synth zae-tunnel-real zae-tunnel-test zae-tunnel-github-actions --quiet",
  );
  const pack = runs.indexOf(
    'pnpm --filter @zeroae/zae-tunnel --filter @zeroae/zae-tunnel-cdk pack --pack-destination "$RUNNER_TEMP/npm"',
  );
  assert.ok(
    runs.indexOf("pnpm --filter '@zeroae/zae-tunnel-infra...' run build") <
      synth,
  );
  assert.ok(
    synth !== -1 && synth < pack,
    "no synth of the real deployment before the packing",
  );
  // Each tarball checked as the public npm registry will get it, before it is kept.
  assert.equal(
    runs[pack + 1],
    'node scripts/ci/check-npm-tarballs.mjs "$RUNNER_TEMP"/npm/*.tgz',
  );
  assert.deepEqual(kept(packages), [
    {
      name: "${{ inputs.call }}-npm",
      path: "${{ runner.temp }}/npm/",
      "if-no-files-found": "error",
    },
    {
      name: "${{ inputs.call }}-assembly",
      path: "infra/cdk.out\npackages/zae-tunnel-cdk/dist/broker.zip\n",
      "if-no-files-found": "error",
    },
  ]);
});

test("the release build packs the crates, builds each from its archive, and keeps the archives for the release's later jobs (#257)", () => {
  const { crates } = releaseBuild().jobs;
  assert.ok(crates, "no job of the release build packs the crates");
  assert.equal(crates["runs-on"], "ubuntu-latest");
  const runs = crates.steps.flatMap(({ run }) => run ?? []);
  assert.ok(
    runs.includes('scripts/ci/release-crates.sh "$RUNNER_TEMP/crates"'),
    runs.join("\n"),
  );
  assert.deepEqual(
    crates.steps
      .filter(({ uses }) => uses?.startsWith("actions/upload-artifact@"))
      .map((step) => step.with),
    [
      {
        name: "${{ inputs.call }}-crates",
        path: "${{ runner.temp }}/crates/",
        "if-no-files-found": "error",
      },
    ],
  );
  for (const step of crates.steps)
    assert.equal(step["continue-on-error"], undefined, JSON.stringify(step));
});

test("the crates' archives are kept only when every crate builds from its own, and the workspace's other members are not packed (#257)", (t) => {
  // A workspace of stand-ins: a crate that another asks for at exactly the version, and a
  // member that is not published.
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-release-crates-"));
  t.after(() => rmSync(folder, { recursive: true }));
  const repository = join(folder, "repository");
  const crate = (path, manifest, lib = "") => {
    mkdirSync(join(repository, path, "src"), { recursive: true });
    writeFileSync(
      join(repository, path, "Cargo.toml"),
      `[package]\nversion = "1.2.3"\nedition = "2024"\nlicense = "MIT"\ndescription = "d"\n${manifest}`,
    );
    writeFileSync(join(repository, path, "src/lib.rs"), lib);
  };
  mkdirSync(join(repository, "scripts/ci"), { recursive: true });
  for (const path of ["scripts/ci/release-crates.sh", "rust-toolchain.toml"])
    copyFileSync(join(root, path), join(repository, path));
  writeFileSync(
    join(repository, "Cargo.toml"),
    '[workspace]\nmembers = ["crates/*", "example"]\nresolver = "3"\n',
  );
  crate("crates/low", 'name = "low"\n', "pub fn low() -> u8 {\n    1\n}\n");
  crate(
    "crates/high",
    'name = "high"\n[dependencies]\nlow = { path = "../low", version = "=1.2.3" }\n',
    "pub fn high() -> u8 {\n    low::low()\n}\n",
  );
  crate("example", 'name = "example"\npublish = false\n');
  const env = { ...process.env, CARGO_NET_OFFLINE: "true" };
  execFileSync("cargo", ["generate-lockfile"], { cwd: repository, env });
  const pack = (out) =>
    spawnSync("bash", ["scripts/ci/release-crates.sh", out], {
      cwd: repository,
      env,
      encoding: "utf8",
    });

  const kept = join(folder, "kept");
  const packed = pack(kept);
  assert.equal(packed.status, 0, packed.stderr);
  assert.deepEqual(readdirSync(kept).sort(), [
    "high-1.2.3.crate",
    "low-1.2.3.crate",
  ]);

  // A crate changed at the same version is built as it is now, not as an earlier run
  // packed it: Cargo takes a crate of a registry, as it takes the archives, never to change.
  writeFileSync(join(repository, "crates/low/src/lib.rs"), "");
  const changed = pack(join(folder, "changed"));
  assert.notEqual(
    changed.status,
    0,
    "high built against the low of the first run",
  );
  assert.match(changed.stderr, /cannot find function `low`/);

  // A crate that reads a file from above its folder packs, and does not build.
  writeFileSync(
    join(repository, "crates/low/src/lib.rs"),
    "pub fn low() -> u8 {\n    1\n}\n",
  );
  writeFileSync(join(repository, "outside.txt"), "");
  writeFileSync(
    join(repository, "crates/high/src/lib.rs"),
    'pub const OUTSIDE: &str = include_str!("../../../outside.txt");\n',
  );
  const refused = join(folder, "refused");
  const broken = pack(refused);
  assert.notEqual(broken.status, 0, broken.stderr);
  assert.match(broken.stderr, /outside\.txt/);
  assert.deepEqual(readdirSync(folder).includes("refused"), false);
});

test("the release build makes the Python package's source distribution, tests a wheel built from it alone, and checks it and every wheel as PyPI would (#257, decision 9)", () => {
  const { program, ...jobs } = releaseBuild().jobs;
  const runs = (job) => job.steps.map(({ run }) => run);
  const at = (job, run) => {
    const index = runs(job).indexOf(run);
    assert.notEqual(index, -1, `${run} is not a step: ${runs(job).join("\n")}`);
    return index;
  };
  const kept = (job) =>
    job.steps.findIndex(({ uses }) =>
      uses?.startsWith("actions/upload-artifact@"),
    );

  // Each platform's wheel, checked on the machine that built it, before it is kept.
  const built = at(
    program,
    'scripts/ci/release-program.sh "$TARGET" "$RUNNER_TEMP/release"',
  );
  const wheels = at(
    program,
    'scripts/ci/check-python-dist.sh "$RUNNER_TEMP"/release/*.whl',
  );
  assert.ok(built < wheels && wheels < kept(program));

  // One source distribution, on Linux on x86-64, built and checked before it is kept.
  const sdist = jobs["python-sdist"];
  assert.ok(sdist, "no job of the release build makes the source distribution");
  assert.equal(sdist["runs-on"], "ubuntu-latest");
  assert.equal(sdist.strategy, undefined);
  assert.ok(runs(sdist).includes("scripts/install-rust.sh"));
  const order = [
    'scripts/ci/release-sdist.sh "$RUNNER_TEMP/sdist"',
    'scripts/ci/check-python-dist.sh "$RUNNER_TEMP"/sdist/*.tar.gz',
    'scripts/ci/test-python-sdist.sh "$RUNNER_TEMP"/sdist/*.tar.gz',
  ].map((run) => at(sdist, run));
  assert.deepEqual(
    order,
    [...order].sort((a, b) => a - b),
  );
  assert.ok(order.at(-1) < kept(sdist));
  assert.deepEqual(sdist.steps[kept(sdist)].with, {
    name: "${{ inputs.call }}-sdist",
    path: "${{ runner.temp }}/sdist/",
    "if-no-files-found": "error",
  });
  // The GitHub release gets what it got before, the binaries and the wheels (#257,
  // decision 11): the source distribution is no artifact of the program's.
  const github = release().jobs["github-release"].steps[0].with.pattern;
  assert.equal(github, "release-program-*");
  assert.ok(!"release-sdist".startsWith(github.slice(0, -1)));
});

// GitHub's standard runners, free for a public repository (#256): no self-hosted runner
// takes a public repository's jobs, since a fork's pull request must never reach one.
const GITHUB_RUNNERS = new Set([
  "ubuntu-latest",
  "ubuntu-24.04-arm",
  "windows-latest",
  "macos-latest",
]);

/**
 * What a `${{ }}` expression comes to, or the text itself when it is not one: `matrix`,
 * `inputs`, `vars` and `github` as the run has them. It reads GitHub's operators and
 * literals, and its functions `contains`, `startsWith`, `format`, `fromJSON` and `always`.
 */
function evaluate(
  template,
  { matrix = {}, inputs = {}, vars = {}, github: event = {} } = {},
) {
  const expression = /^\$\{\{\s*(.*?)\s*\}\}$/s.exec(template)?.[1];
  if (expression === undefined) return template;
  const js = expression.replace(
    /'[^']*'|([=!])=|\b(matrix|inputs|vars|github|strategy)\.([\w-]+)/g,
    (whole, operator, context, name) =>
      operator
        ? `${operator}==`
        : context
          ? `${context}[${JSON.stringify(name)}]`
          : whole,
  );
  const text = (value) => String(value).toLowerCase();
  const functions = {
    contains: (within, part) =>
      Array.isArray(within)
        ? within.includes(part)
        : text(within).includes(text(part)),
    startsWith: (whole, start) => text(whole).startsWith(text(start)),
    format: (shape, ...values) =>
      shape.replace(/\{(\d+)\}/g, (_, at) => String(values[at])),
    fromJSON: (json) => JSON.parse(json),
    always: () => true,
  };
  const github = { run_id: "1", run_attempt: "1", ...event };
  const strategy = { "job-index": 0 };
  return new Function(
    "matrix",
    "inputs",
    "vars",
    "github",
    "strategy",
    ...Object.keys(functions),
    `return (${js});`,
  )(matrix, inputs, vars, github, strategy, ...Object.values(functions));
}

/** Every combination of the values that `axes` gives each of its names a list of. */
const combinations = (axes) =>
  Object.entries(axes).reduce(
    (made, [name, values]) =>
      made.flatMap((each) =>
        values.map((value) => ({ ...each, [name]: value })),
      ),
    [{}],
  );

/**
 * The runs a job of a workflow can have: each option of the workflow's inputs, or none
 * given, as on a push or a schedule; each platform as the release build's targets; and
 * each entry of the job's matrix.
 */
function runsOf(workflow, job) {
  // An input may be declared under more than one trigger, with its options under one.
  const options = {};
  for (const trigger of ["workflow_dispatch", "workflow_call"]) {
    for (const [name, input] of Object.entries(
      workflow.on?.[trigger]?.inputs ?? {},
    )) {
      options[name] = [
        ...new Set([...(options[name] ?? []), ...(input.options ?? [])]),
      ];
    }
  }
  const given = Object.fromEntries(
    Object.entries(options).flatMap(([name, values]) =>
      name === "targets"
        ? [[name, [JSON.stringify(PLATFORMS)]]]
        : values.length
          ? [[name, [...values, undefined]]]
          : [],
    ),
  );
  return combinations(given).flatMap((inputs) => {
    const axes = Object.fromEntries(
      Object.entries(job.strategy?.matrix ?? {}).map(([name, values]) => [
        name,
        typeof values === "string" ? evaluate(values, { inputs }) : values,
      ]),
    );
    return combinations(axes).map((matrix) => ({ matrix, inputs }));
  });
}

test("the runs of a job take each option an input has under any trigger that declares it", () => {
  // examples.yml declares `system` under both triggers, and only the dispatch's has options.
  const workflow = {
    on: {
      workflow_dispatch: {
        inputs: { system: { type: "choice", options: ["linux", "windows"] } },
      },
      workflow_call: { inputs: { system: { type: "string" } } },
    },
  };
  assert.deepEqual(
    runsOf(workflow, {}).map(({ inputs }) => inputs.system),
    ["linux", "windows", undefined],
  );
});

const LEVELS = { none: 0, read: 1, write: 2 };

// What a job may do with the token: its own permissions, else its workflow's.
const grantOf = (workflow, job) =>
  job.permissions ?? workflow.permissions ?? {};

test("a job that calls a workflow here grants every permission the called workflow's jobs ask for", () => {
  let calls = 0;
  for (const file of workflows) {
    const workflow = parse(read(`.github/workflows/${file}`));
    for (const [name, job] of Object.entries(workflow.jobs)) {
      const called = /^\.\/\.github\/workflows\/(.+)$/.exec(
        job.uses ?? "",
      )?.[1];
      if (!called) continue;
      calls += 1;
      const granted = grantOf(workflow, job);
      const target = parse(read(`.github/workflows/${called}`));
      for (const [inner, innerJob] of Object.entries(target.jobs)) {
        for (const [scope, level] of Object.entries(
          grantOf(target, innerJob),
        )) {
          assert.ok(
            LEVELS[granted[scope] ?? "none"] >= LEVELS[level],
            `${file}: ${name} grants ${scope}: ${granted[scope] ?? "none"}, but ${called}'s ${inner} asks for ${level}`,
          );
        }
      }
    }
  }
  assert.ok(calls > 0);
});

test("every job of every workflow runs on one of GitHub's standard runners, whatever the repository's variables say", () => {
  const anyVariable = new Proxy({}, { get: () => "true" });
  let judged = 0;
  for (const file of workflows) {
    const workflow = parse(read(`.github/workflows/${file}`));
    for (const [name, job] of Object.entries(workflow.jobs)) {
      // A call runs the called workflow's jobs, which are judged in their own file.
      if (job.uses) continue;
      for (const run of runsOf(workflow, job)) {
        for (const vars of [{}, anyVariable]) {
          const runner = evaluate(job["runs-on"], { ...run, vars });
          assert.ok(
            GITHUB_RUNNERS.has(runner),
            `${file}: ${name} runs on ${JSON.stringify(runner)} in ${JSON.stringify(run)}`,
          );
          judged += 1;
        }
      }
    }
  }
  assert.ok(judged > 0);
});

test("every pull request runs the workspace's tests on Windows and macOS, as rust (windows) and rust (macos), and the Linux workers wait for Linux's build alone", () => {
  const { on, jobs } = parse(read(".github/workflows/checks.yml"));
  assert.ok("pull_request" in on);
  // What GitHub names a job's run: its name, or its id and its matrix entry.
  const nameOf = (id, job, matrix) =>
    job.name
      ? job.name.replace(/\$\{\{.*?\}\}/g, (part) => evaluate(part, { matrix }))
      : Object.keys(matrix).length
        ? `${id} (${Object.values(matrix).join(", ")})`
        : id;
  const runs = Object.entries(jobs).flatMap(([id, job]) =>
    job.uses ? [] : runsOf({}, job).map(({ matrix }) => ({ id, job, matrix })),
  );
  for (const system of ["windows", "macos"]) {
    const name = `rust (${system})`;
    const found = runs.filter(
      (it) => nameOf(it.id, it.job, it.matrix) === name,
    );
    assert.equal(found.length, 1, `no single run of the checks is ${name}`);
    const [{ job, matrix }] = found;
    assert.equal(job.if, undefined, `a pull request does not start ${name}`);
    assert.equal(evaluate(job["runs-on"], { matrix }), `${system}-latest`);
    const steps = job.steps.filter(
      (step) =>
        step.if === undefined || evaluate(`\${{ ${step.if} }}`, { matrix }),
    );
    const runOf = (command) => steps.find(({ run }) => run === command);
    // Nextest runs the tests of every binary in one pool, and `cargo test` the
    // documentation tests that it leaves out.
    assert.ok(runOf("scripts/ci/install-nextest.sh"), name);
    assert.ok(runOf("cargo nextest run --workspace --locked"), name);
    assert.ok(runOf("cargo test --workspace --locked --doc"), name);
    // The agent's install, for the runner's user, as a LaunchAgent or the Run key.
    const install = runOf(
      "cargo test -p zae-tunnel --test installed --locked -- --ignored --nocapture",
    );
    assert.equal(install?.env?.ZAE_TUNNEL_TEST_INSTALL, 1, name);
  }
  // The workers run the archive that Linux's build makes, and wait for nothing else.
  const producer = jobs[jobs["rust-tests"].needs];
  assert.ok(producer, "the workers need no single job");
  for (const run of runsOf({}, producer))
    assert.equal(evaluate(producer["runs-on"], run), "ubuntu-latest");
});

test("every pull request runs a dry run of the release build, for every platform the release builds", () => {
  const checks = parse(read(".github/workflows/checks.yml"));
  assert.ok("pull_request" in checks.on);
  const dryRun = checks.jobs["release-build"];
  assert.equal(dryRun.uses, "./.github/workflows/release-build.yml");
  assert.equal(dryRun.with.call, "dry-run");
  assert.deepEqual(JSON.parse(dryRun.with.targets), PLATFORMS);
  // Whatever calls the build may hold no credential, as a pull request's checks do.
  const callers = callersOf("release-build.yml").map(
    (text) => parse(text).name,
  );
  assert.deepEqual(callers.sort(), ["Checks", "Release"]);
  assert.deepEqual(
    credentialProblems(
      read(".github/workflows/release-build.yml"),
      callersOf("release-build.yml"),
    ),
    [],
  );
});

// The jobs of the release that publish or deploy.
const OUTWARD = [
  "deploy",
  "github-release",
  "npm",
  "crates-io",
  "pypi",
  "handbook",
];

test("before anything is published or deployed, the full list passes on Linux and the short subset on Windows and macOS, the three built at once and then run at once", () => {
  const { jobs } = release();
  const calls = Object.entries(jobs).filter(
    ([, job]) => job.uses === "./.github/workflows/examples.yml",
  );
  // One call, after the test deployment that its runs run against.
  assert.deepEqual(
    calls.map(([name]) => name),
    ["examples"],
  );
  const [[, call]] = calls;
  assert.deepEqual(call.with, releaseCall("201").inputs);
  assert.equal(call.needs, "test-deployment");
  assert.deepEqual(call.permissions, { contents: "read", "id-token": "write" });
  assert.deepEqual(call.secrets, {
    AWS_DEPLOY_ROLE_ARN: "${{ secrets.AWS_DEPLOY_ROLE_ARN }}",
  });

  // In two stages: the programs for the three systems, at once, then the three runs, at
  // once, each after every build, since a job that needs a matrix waits for all its legs.
  // A run that fails leaves the others to finish and remove what they made.
  const { build, run } = examplesRun().jobs;
  for (const job of [build, run]) {
    assert.deepEqual(
      legsOf(job, releaseCall("201")).map((leg) => [
        leg.matrix.system,
        judge(job.env.LIST, leg),
      ]),
      [
        ["linux", "full"],
        ["windows", "subset"],
        ["macos", "subset"],
      ],
    );
    assert.equal(job.strategy["max-parallel"], undefined);
  }
  assert.equal(run.needs, "build");
  assert.equal(run.strategy["fail-fast"], false);
  // Each leg's programs are its own artifact, which its run takes.
  const upload = build.steps.find(({ uses }) =>
    uses?.startsWith("actions/upload-artifact@"),
  ).with;
  const download = run.steps.find(({ uses }) =>
    uses?.startsWith("actions/download-artifact@"),
  ).with;
  assert.equal(upload.name, "examples-${{ matrix.system }}");
  assert.equal(download.name, upload.name);

  // The examples' workflow is the one a deploy to main starts, called with its inputs,
  // and it runs against the test deployment on a release's tag as on main.
  const { on, jobs: examples } = examplesRun();
  assert.deepEqual(on.workflow_call.inputs, {
    system: {
      description:
        "The system it runs on: linux, windows or macos, or all for the three at once",
      type: "string",
      default: "linux",
    },
    list: {
      description:
        "subset, or full, which runs on Linux alone, and beside which Windows and macOS run the subset with all",
      type: "string",
      default: "subset",
    },
  });
  assert.deepEqual(on.workflow_call.secrets, {
    AWS_DEPLOY_ROLE_ARN: { required: true },
  });
  assert.equal(
    examples.run.if,
    "github.ref == 'refs/heads/main' || startsWith(github.ref, 'refs/tags/v')",
  );
});

test("a release's call of the examples is never cancelled by a run of main's, and gives way to another run for as long as that run can take", (t) => {
  const { jobs } = examplesRun();
  const { group } = jobs.run.concurrency;

  // GitHub cancels the run that waits in a group when another queues in it: no run of
  // main's is ever in a group of a release's, and no leg of a release's call in another
  // leg's. Two releases hold each other apart by each system's test user's tunnels alone.
  const legs = (run) => legsOf(jobs.run, run);
  const groupsOfMain = new Set(
    MAIN_RUNS.flatMap(legs).map((leg) => judge(group, leg)),
  );
  const calls = [releaseCall("201"), releaseCall("202", "v1.2.4")].flatMap(
    legs,
  );
  for (const leg of calls)
    assert.ok(!groupsOfMain.has(judge(group, leg)), JSON.stringify(leg));
  assert.equal(
    new Set(calls.map((leg) => judge(group, leg))).size,
    calls.length,
  );

  // Its run gives way for as long as another run can take (scripts/examples/full.mjs),
  // within its job's time: the list's own, which holds a run of main's
  // (scripts/examples.test.mjs), and that give-way beside it.
  const step = jobs.run.steps.at(-1);
  const minutesOf = (leg) => judge(jobs.run["timeout-minutes"], leg);
  const listMinutes = {
    full: minutesOf(legs(MAIN_RUNS.at(-1))[0]),
    subset: 30,
  };
  for (const leg of calls) {
    assert.equal(
      minutesOf(leg),
      listMinutes[fullList(leg) ? "full" : "subset"] +
        RELEASE_GIVE_WAY / 60_000,
      JSON.stringify(leg),
    );
  }

  // `--release` on a release's run, of either list, and on no run of main's. `node` is a
  // stand-in that prints what it was given.
  const bin = mkdtempSync(join(tmpdir(), "zae-tunnel-examples-run-"));
  t.after(() => rmSync(bin, { recursive: true }));
  writeFileSync(join(bin, "node"), '#!/bin/sh\necho "$@"\n', { mode: 0o755 });
  const argumentsOf = (run, list) => {
    const env = Object.fromEntries(
      Object.entries(step.env ?? {}).map(([name, value]) => [
        name,
        String(judge(value, run)),
      ]),
    );
    const bash = spawnSync("bash", ["-eo", "pipefail", "-c", step.run], {
      env: {
        PATH: `${bin}:${process.env.PATH}`,
        RUNNER_TEMP: "/runner",
        LIST: list,
        ...env,
      },
      encoding: "utf8",
    });
    assert.equal(bash.status, 0, bash.stderr);
    return bash.stdout;
  };
  const [linux, windows] = legs(releaseCall("201"));
  assert.equal(
    argumentsOf(linux, "full"),
    "scripts/examples/run.mjs --full --release /runner/examples\n",
  );
  assert.equal(
    argumentsOf(windows, "subset"),
    "scripts/examples/run.mjs --release /runner/examples\n",
  );
  assert.equal(
    argumentsOf(legs(MAIN_RUNS[0])[0], "subset"),
    "scripts/examples/run.mjs /runner/examples\n",
  );
  assert.equal(
    argumentsOf(legs(MAIN_RUNS.at(-1))[0], "full"),
    "scripts/examples/run.mjs --full /runner/examples\n",
  );
});

test("a release publishes and deploys only after its checks, its build and every run of the examples have passed", () => {
  const { jobs } = release();
  const gates = [
    "version",
    "checks",
    "build",
    "deploy-role",
    "test-deployment",
    "examples",
  ];
  // And, after all of them, the job that starts main's deploy of the test deployment
  // again (#248), which publishes and deploys nothing itself.
  assert.deepEqual(
    Object.keys(jobs).sort(),
    [...gates, ...OUTWARD, "test-deployment-back"].sort(),
  );
  for (const name of OUTWARD) {
    for (const gate of gates) {
      assert.ok(
        before(jobs, name).has(gate),
        `${name} does not wait for ${gate}`,
      );
    }
    assert.equal(jobs[name].if, undefined, name);
  }
  // Nothing goes on when a step fails.
  for (const job of Object.values(jobs)) {
    for (const step of [job, ...(job.steps ?? [])]) {
      assert.equal(step["continue-on-error"], undefined);
    }
  }
});

test("the real deployment is deployed by a release and nothing else, from what the release built", () => {
  // No other workflow deploys it.
  for (const name of workflows) {
    for (const [jobName, job] of Object.entries(
      parse(read(`.github/workflows/${name}`)).jobs,
    )) {
      for (const { run } of job.steps ?? []) {
        if (/\bcdk\b.*\bdeploy\b.*zae-tunnel-real/.test(run ?? "")) {
          assert.deepEqual([name, jobName], ["release.yml", "deploy"], run);
        }
      }
    }
  }

  const { deploy, build } = release().jobs;
  assert.deepEqual(deploy.permissions, {
    contents: "read",
    "id-token": "write",
  });
  // With an environment the job's token is not the one the role lets in.
  assert.equal(deploy.environment, undefined);
  // One deploy at a time, never cancelled.
  assert.deepEqual(deploy.concurrency, {
    group: "deploy-real",
    "cancel-in-progress": false,
  });
  // It builds nothing and runs no dependency's install script: the whole list, so that a
  // step more is a decision. As the test deployment's deploy (deploy-test.yml).
  assert.deepEqual(
    deploy.steps.map(({ run, uses }) => run ?? uses.split("@")[0]),
    [
      deployTest().jobs.deploy.steps[0].run,
      "actions/checkout",
      "pnpm/action-setup",
      "actions/setup-node",
      "pnpm install --frozen-lockfile --ignore-scripts --filter ./infra",
      "actions/download-artifact",
      'node infra/check-assembly.ts "$RUNNER_TEMP/build/infra/cdk.out"',
      'node infra/check-build.ts "$BROKER" "$RUNNER_TEMP/build/packages/zae-tunnel-cdk/dist/broker.zip" 1',
      "aws-actions/configure-aws-credentials",
      deploy.steps.find(({ env }) => env?.UPDATED).run,
      'infra/node_modules/.bin/cdk deploy zae-tunnel-real --app "$RUNNER_TEMP/build/infra/cdk.out" --require-approval never --outputs-file "$RUNNER_TEMP/outputs.json"',
      'node infra/check-build.ts "$RUNNER_TEMP/outputs.json" zae-tunnel-real "$RUNNER_TEMP/build/packages/zae-tunnel-cdk/dist/broker.zip"',
    ],
  );
  assert.deepEqual(deploy.steps[0].env, {
    ROLE: "${{ secrets.AWS_DEPLOY_ROLE_ARN }}",
  });
  // What the release build made, out of the checkout.
  const download = deploy.steps.find(({ uses }) =>
    uses?.startsWith("actions/download-artifact@"),
  );
  assert.deepEqual(download.with, {
    name: `${build.with.call}-assembly`,
    path: "${{ runner.temp }}/build",
  });
  const signIn = deploy.steps.find(({ uses }) =>
    uses?.startsWith("aws-actions/configure-aws-credentials@"),
  );
  assert.deepEqual(signIn.with, {
    "role-to-assume": "${{ secrets.AWS_DEPLOY_ROLE_ARN }}",
    "aws-region": "us-east-1",
    "mask-aws-account-id": true,
  });

  // Of the release's own jobs, only the two deploys ask for a token for AWS, and the
  // check of the role's own stack, which reads it before them (#275): the role lets in
  // the release's workflow, so another job of it could deploy too. A workflow
  // it calls is let in by its own file (infra/). A job in an environment, as a
  // registry's is (ADR-0001-010), has the environment in its token's subject, which the
  // role does not let in (infra/github-actions.ts).
  const ownTokens = Object.entries(release().jobs)
    .filter(
      ([, job]) =>
        !job.uses &&
        job.permissions?.["id-token"] === "write" &&
        job.environment === undefined,
    )
    .map(([name]) => name);
  assert.deepEqual(ownTokens, ["deploy-role", "test-deployment", "deploy"]);
});

// The deploy role's stack is deployed by hand (infra/README.md), and a change of
// infra/github-actions.ts that nobody deployed showed only when a release could not sign
// in (#268). A job signs in as the role and compares its stack with what the build made
// of github-actions.ts (infra/check-deploy-role.ts, and infra/test for the check itself);
// when the role does not let it in, it reads nothing, and says which stack to deploy.
const DEPLOY_ROLE_STACK = "zae-tunnel-github-actions";
const DEPLOY_ROLE_COMMAND = `pnpm --filter ./infra run cdk deploy ${DEPLOY_ROLE_STACK} --profile <your profile>`;

/** That a job checks the deploy role's stack, against the assembly in `artifact`. */
function checksDeployRole(job, artifact) {
  assert.deepEqual(job.permissions, { contents: "read", "id-token": "write" });
  // With an environment the job's token is not the one the role lets in.
  assert.equal(job.environment, undefined);
  // It builds nothing and installs nothing: the whole list, so that a step more is a
  // decision.
  assert.deepEqual(
    job.steps.map(({ run, uses }) => run ?? uses.split("@")[0]),
    [
      deployTest().jobs.deploy.steps[0].run,
      "actions/checkout",
      "actions/setup-node",
      "actions/download-artifact",
      "aws-actions/configure-aws-credentials",
      job.steps.find(({ if: when }) => when)?.run,
      "scripts/check-toolset.sh aws",
      'node infra/check-deploy-role.ts "$RUNNER_TEMP/build/infra/cdk.out"',
    ],
  );
  assert.deepEqual(job.steps[0].env, {
    ROLE: "${{ secrets.AWS_DEPLOY_ROLE_ARN }}",
  });
  const download = job.steps.find(({ uses }) =>
    uses?.startsWith("actions/download-artifact@"),
  );
  assert.deepEqual(download.with, {
    name: artifact,
    path: "${{ runner.temp }}/build",
  });
  const signIn = job.steps.find(({ uses }) =>
    uses?.startsWith("aws-actions/configure-aws-credentials@"),
  );
  assert.deepEqual(signIn.with, {
    "role-to-assume": "${{ secrets.AWS_DEPLOY_ROLE_ARN }}",
    "aws-region": "us-east-1",
    "mask-aws-account-id": true,
  });

  // A role that does not let the job in is one deployed before a change that lets it
  // in, as #268's: the step after the sign-in says so, when the sign-in alone failed.
  const report = job.steps[job.steps.indexOf(signIn) + 1];
  assert.equal(
    report.if,
    `failure() && steps.${signIn.id}.outcome == 'failure'`,
  );
  const bash = spawnSync("bash", ["-eo", "pipefail", "-c", report.run], {
    env: { PATH: process.env.PATH },
    encoding: "utf8",
  });
  assert.equal(bash.status, 1, bash.stderr);
  assert.equal(
    bash.stdout,
    `::error::This workflow could not sign in as the deploy role, which the stack ${DEPLOY_ROLE_STACK} holds. It is deployed by hand, and a change of infra/github-actions.ts that lets this workflow in takes effect only once it is deployed again, as infra/README.md says: ${DEPLOY_ROLE_COMMAND}\n`,
  );
}

test("a release checks the deploy role's stack before any job that signs in as the role, and names the stack when it is out of date (#275)", () => {
  const { jobs } = release();
  const ours = jobs["deploy-role"];
  assert.ok(ours, "the release does not check the deploy role's stack");
  checksDeployRole(ours, `${jobs.build.with.call}-assembly`);
  // Against what the release built of github-actions.ts.
  assert.deepEqual([ours.needs].flat(), ["build"]);
  const runs = releaseBuild().jobs.packages.steps.flatMap(
    ({ run }) => run ?? [],
  );
  assert.ok(
    runs.some(
      (run) =>
        /^pnpm --filter \.\/infra run cdk synth .* --quiet$/.test(run) &&
        run.split(" ").includes(DEPLOY_ROLE_STACK),
    ),
    runs.join("\n"),
  );

  // Every other job that is handed the role waits for it, so that a stale role fails
  // first, and says why.
  const signsIn = Object.entries(jobs)
    .filter(([name]) => name !== "deploy-role")
    .filter(([, job]) => JSON.stringify(job).includes("AWS_DEPLOY_ROLE_ARN"))
    .map(([name]) => name);
  assert.ok(signsIn.includes("test-deployment"), signsIn.join());
  for (const name of signsIn)
    assert.ok(before(jobs, name).has("deploy-role"), name);
});

test("after a merge, main's deploy checks the deploy role's stack, and names it when it is out of date (#275)", () => {
  const { jobs } = deployTest();
  const ours = jobs["deploy-role"];
  assert.ok(ours, "main's deploy does not check the deploy role's stack");
  checksDeployRole(
    ours,
    jobs.build.steps.find(({ uses }) =>
      uses?.startsWith("actions/upload-artifact@"),
    ).with.name,
  );
  // Beside the test deployment's deploy, which it does not hold up.
  assert.equal(ours.needs, "build");
  const synth = steps(jobs.build).find((run) =>
    /^pnpm --filter \.\/infra run cdk synth /.test(run),
  );
  assert.ok(synth.split(" ").includes(DEPLOY_ROLE_STACK), synth);
});

test("before its examples, a release deploys to the test deployment the build it deploys to the real one (#248)", () => {
  // Only main's deploy and the release's deploy the test deployment.
  for (const name of workflows) {
    for (const [jobName, job] of Object.entries(
      parse(read(`.github/workflows/${name}`)).jobs,
    )) {
      for (const { run } of job.steps ?? []) {
        if (/\bcdk\b.*\bdeploy\b.*zae-tunnel-test/.test(run ?? "")) {
          assert.ok(
            [
              ["deploy-test.yml", "deploy"],
              ["release.yml", "test-deployment"],
            ].some((it) => isDeepStrictEqual(it, [name, jobName])),
            `${name} ${jobName}: ${run}`,
          );
        }
      }
    }
  }

  const { jobs } = release();
  const ours = jobs["test-deployment"];
  // After the checks, and before the examples, so that each of their runs runs against it.
  // And after the check of the deploy role's stack (#275).
  assert.deepEqual([ours.needs].flat().sort(), [
    "build",
    "checks",
    "deploy-role",
  ]);
  assert.equal(jobs.examples.needs, "test-deployment");
  // In the group of main's deploy, so that one waits for the other, never cancelled, as
  // CloudFormation refuses a second update of a stack under way.
  assert.deepEqual(ours.concurrency, {
    group: deployTest().concurrency.group,
    "cancel-in-progress": false,
  });
  assert.deepEqual(ours.permissions, {
    contents: "read",
    "id-token": "write",
  });
  assert.equal(ours.environment, undefined);
  // As the real deployment's deploy, from the same artifact of the release build, so that
  // both brokers run one build of the Lambda; and it fails unless the test deployment
  // then shows that build. Beside the real deploy's check of the test deployment, and
  // the step that names its broker for that check (the test below).
  const { deploy } = jobs;
  const names = (job) =>
    job.steps
      .filter(
        ({ id, env }) =>
          !["broker", "updated"].includes(id) && !env?.BROKER && !env?.UPDATED,
      )
      .map(({ run, uses }) => run ?? uses.split("@")[0]);
  const real = names(deploy);
  assert.deepEqual(
    names(ours),
    real
      .slice(0, real.indexOf("aws-actions/configure-aws-credentials") + 1)
      .concat([
        'infra/node_modules/.bin/cdk deploy zae-tunnel-test --app "$RUNNER_TEMP/build/infra/cdk.out" --require-approval never --outputs-file "$RUNNER_TEMP/outputs.json"',
        'node infra/check-build.ts "$RUNNER_TEMP/outputs.json" zae-tunnel-test "$RUNNER_TEMP/build/packages/zae-tunnel-cdk/dist/broker.zip"',
      ]),
  );
  const withOf = (job, action) =>
    job.steps.find(({ uses }) => uses?.startsWith(`${action}@`)).with;
  for (const action of [
    "actions/download-artifact",
    "aws-actions/configure-aws-credentials",
  ]) {
    assert.deepEqual(withOf(ours, action), withOf(deploy, action), action);
  }
  assert.deepEqual(ours.steps[0].env, deploy.steps[0].env);

  // The release build's assembly holds both deployments, and the deploy role's stack.
  const runs = releaseBuild().jobs.packages.steps.flatMap(
    ({ run }) => run ?? [],
  );
  assert.ok(
    runs.includes(
      "pnpm --filter ./infra run cdk synth zae-tunnel-real zae-tunnel-test zae-tunnel-github-actions --quiet",
    ),
    runs.join("\n"),
  );
});

test("a release whose test deployment shows another build when its examples end deploys and publishes nothing (#248)", async (t) => {
  const { jobs } = release();
  const ours = jobs["test-deployment"];
  const { deploy } = jobs;

  // The test deployment's job names its broker, from what its deploy wrote.
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-test-broker-"));
  t.after(() => rmSync(folder, { recursive: true }));
  const named = ours.steps.find(({ id }) => id === "broker");
  assert.equal(ours.outputs.broker, "${{ steps.broker.outputs.url }}");
  assert.ok(
    ours.steps.indexOf(named) >
      ours.steps.findIndex(({ run }) =>
        run?.startsWith("infra/node_modules/.bin/cdk deploy zae-tunnel-test"),
      ),
  );
  let shows;
  // RFC 9728's document, with the build in what is ours (spec #360, decision 45).
  const broker = createServer((request, response) => {
    if (request.url !== "/.well-known/oauth-protected-resource")
      return response.writeHead(404).end("{}");
    response
      .writeHead(200)
      .end(JSON.stringify({ zae_tunnel: { build: shows } }));
  });
  await new Promise((resolve) => broker.listen(0, "127.0.0.1", resolve));
  t.after(() => broker.close());
  const url = `http://127.0.0.1:${broker.address().port}`;
  writeFileSync(
    join(folder, "outputs.json"),
    JSON.stringify({ "zae-tunnel-test": { BrokerUrl: url, Other: "x" } }),
  );
  writeFileSync(join(folder, "github-output"), "");
  const bash = (step, env) =>
    new Promise((resolve) =>
      execFile(
        "bash",
        ["-eo", "pipefail", "-c", step.run],
        {
          cwd: root,
          env: { PATH: process.env.PATH, RUNNER_TEMP: folder, ...env },
        },
        (error, stdout, stderr) =>
          resolve({ code: error?.code ?? 0, text: stdout + stderr }),
      ),
    );
  const wrote = await bash(named, {
    GITHUB_OUTPUT: join(folder, "github-output"),
  });
  assert.equal(wrote.code, 0, wrote.text);
  assert.equal(
    readFileSync(join(folder, "github-output"), "utf8"),
    `url=${url}\n`,
  );

  // The real deploy waits for it and for every run of the examples, and before it
  // signs in, checks that the test deployment still shows the release's build: a deploy
  // of main's since would have run the examples against another. Every job that
  // publishes waits for the real deploy.
  assert.ok(before(jobs, "deploy").has("test-deployment"));
  assert.ok(before(jobs, "deploy").has("examples"));
  assert.ok([deploy.needs].flat().includes("test-deployment"));
  for (const name of OUTWARD.filter((it) => it !== "deploy")) {
    assert.ok(before(jobs, name).has("deploy"), name);
  }
  const check = deploy.steps.find(({ run }) =>
    run?.startsWith('node infra/check-build.ts "$BROKER"'),
  );
  assert.ok(check, "the real deploy does not check the test deployment");
  assert.deepEqual(check.env, {
    BROKER: "${{ needs.test-deployment.outputs.broker }}",
  });
  assert.ok(
    deploy.steps.indexOf(check) <
      deploy.steps.findIndex(({ uses }) =>
        uses?.startsWith("aws-actions/configure-aws-credentials@"),
      ),
  );

  // Run against a stand-in of the test deployment's broker, with the release's build.
  const zip = join(folder, "build/packages/zae-tunnel-cdk/dist/broker.zip");
  mkdirSync(join(zip, ".."), { recursive: true });
  writeFileSync(zip, "test");
  // The SHA-256 of "test".
  const build =
    "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
  shows = "another";
  const other = await bash(check, { BROKER: url });
  assert.equal(other.code, 1, other.text);
  assert.match(other.text, /does not show build 9f86d0.*, but another/);
  shows = build;
  const same = await bash(check, { BROKER: url });
  assert.equal(same.code, 0, same.text);
});

test("a release whose test deployment changed in any way since its deploy, while its examples ran, deploys and publishes nothing (#248)", async (t) => {
  const { jobs } = release();
  const ours = jobs["test-deployment"];
  const { deploy } = jobs;

  // A deploy of main's that changes only the construct or our CDK app leaves the
  // broker's build as it was, so the check of the build above does not see it. When
  // the test stack was last changed does: the test deployment's job writes it down
  // after its deploy, and the real deploy, signed in, finds it the same.
  const wrote = ours.steps.find(({ id }) => id === "updated");
  assert.ok(wrote, "the test deployment's job writes down no time");
  assert.equal(ours.outputs.updated, "${{ steps.updated.outputs.time }}");
  assert.ok(
    ours.steps.indexOf(wrote) >
      ours.steps.findIndex(({ run }) =>
        run?.startsWith("infra/node_modules/.bin/cdk deploy zae-tunnel-test"),
      ),
  );
  const check = deploy.steps.find(({ env }) => env?.UPDATED);
  assert.ok(
    check,
    "the real deploy does not check when the test stack changed",
  );
  assert.deepEqual(check.env, {
    UPDATED: "${{ needs.test-deployment.outputs.updated }}",
  });
  const at = (start) =>
    deploy.steps.findIndex(
      ({ run, uses }) => (run ?? uses)?.startsWith(start) ?? false,
    );
  assert.ok(
    at("aws-actions/configure-aws-credentials@") < deploy.steps.indexOf(check),
  );
  assert.ok(
    deploy.steps.indexOf(check) <
      at("infra/node_modules/.bin/cdk deploy zae-tunnel-real"),
  );

  // Run against a stand-in of AWS's command line: the GitHub Actions role may only
  // assume the roles `cdk bootstrap` made (infra/github-actions.ts), so the stack is
  // read as CDK's deploy role, which may read it (docs/research/
  // 2026-12-07-cdk-bootstrap-in-an-account-that-limits-iam.md, fact 3).
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-test-updated-"));
  t.after(() => rmSync(folder, { recursive: true }));
  mkdirSync(join(folder, "bin"));
  writeFileSync(
    join(folder, "bin", "aws"),
    `#!/usr/bin/env bash
echo "$*" >>"$STAND_IN_LOG"
case "$1 $2" in
  "--version "*) echo "aws-cli/2.0.0" ;;
  "sts get-caller-identity") echo 123456789012 ;;
  "sts assume-role")
    [[ "$*" == *"--role-arn arn:aws:iam::123456789012:role/cdk-hnb659fds-deploy-role-123456789012-us-east-1 "* ]] || exit 3
    printf 'the-key\tthe-secret\tthe-token\n' ;;
  "cloudformation describe-stacks")
    [[ "$AWS_ACCESS_KEY_ID $AWS_SECRET_ACCESS_KEY $AWS_SESSION_TOKEN" == "the-key the-secret the-token" ]] || exit 4
    [[ "$*" == *"--stack-name zae-tunnel-test "* ]] || exit 5
    echo "$STAND_IN_UPDATED" ;;
  *) exit 2 ;;
esac
`,
    { mode: 0o755 },
  );
  const bash = (step, env) =>
    new Promise((resolve) =>
      execFile(
        "bash",
        ["-eo", "pipefail", "-c", step.run],
        {
          cwd: root,
          env: {
            PATH: `${join(folder, "bin")}:${process.env.PATH}`,
            AWS_REGION: "us-east-1",
            STAND_IN_LOG: join(folder, "log"),
            ...env,
          },
        },
        (error, stdout, stderr) =>
          resolve({ code: error?.code ?? 0, text: stdout + stderr }),
      ),
    );
  const deployed = "2026-12-08T06:27:31.652000+00:00";
  writeFileSync(join(folder, "github-output"), "");
  const written = await bash(wrote, {
    GITHUB_OUTPUT: join(folder, "github-output"),
    STAND_IN_UPDATED: deployed,
  });
  assert.equal(written.code, 0, written.text);
  assert.equal(
    readFileSync(join(folder, "github-output"), "utf8"),
    `time=${deployed}\n`,
  );

  const later = await bash(check, {
    UPDATED: deployed,
    STAND_IN_UPDATED: "2026-12-08T08:01:02.003000+00:00",
  });
  assert.equal(later.code, 1, later.text);
  assert.match(later.text, /changed after the release deployed it/);
  const none = await bash(check, { UPDATED: "", STAND_IN_UPDATED: deployed });
  assert.equal(none.code, 1, none.text);
  const same = await bash(check, {
    UPDATED: deployed,
    STAND_IN_UPDATED: deployed,
  });
  assert.equal(same.code, 0, same.text);
});

const NPM_REGISTRY = "https://registry.npmjs.org";
const PYPI_UPLOAD = "https://upload.pypi.org/legacy/";
// The list of twine and all it needs, each by its hashes, and how a job installs from it;
// and the same of pypi-attestations, which signs each file before twine uploads it.
const TWINE_LIST = "scripts/ci/twine.txt";
const TWINE_INSTALL =
  /pip install [^\n]*--require-hashes [^\n]*--only-binary :all: [^\n]*-r "?[^\s"]*scripts\/ci\/twine\.txt"?/;
const ATTESTATIONS_LIST = "scripts/ci/pypi-attestations.txt";
const ATTESTATIONS_INSTALL =
  /pip install [^\n]*--require-hashes [^\n]*--only-binary :all: [^\n]*-r "?[^\s"]*scripts\/ci\/pypi-attestations\.txt"?/;

test("the binaries and wheels go to the release's GitHub release, then the crates to crates.io, the npm packages to the public npm registry, the wheels and the source distribution to PyPI, and nothing to any other registry (#257)", () => {
  const { jobs } = release();
  const { build } = jobs;

  // The GitHub release, which is public, as the repository is. Its job runs none of
  // the release's code: it takes the files the build made, and holds the one token
  // that may write.
  const github = jobs["github-release"];
  assert.deepEqual(github.permissions, { contents: "write" });
  assert.deepEqual(
    github.steps.map(({ uses }) => uses?.split("@")[0]),
    ["actions/download-artifact", undefined],
  );
  assert.deepEqual(github.steps[0].with, {
    pattern: `${build.with.call}-program-*`,
    "merge-multiple": true,
    path: "${{ runner.temp }}/release",
  });
  assert.deepEqual(github.steps[1].env, {
    GH_TOKEN: "${{ github.token }}",
    REPOSITORY: "${{ github.repository }}",
    TAG: "${{ github.ref_name }}",
  });
  assert.match(
    github.steps[1].run,
    /^ *gh release create "\$TAG" --repo "\$REPOSITORY" --verify-tag --title "\$TAG" --generate-notes "\$\{notes\[@\]\}" "\$\{prerelease\[@\]\}" "\$RUNNER_TEMP"\/release\/\*$/m,
  );

  // The public npm registry, signed in to as the release itself (ADR-0001-010): a job of the
  // release workflow, on GitHub's own runner, in the environment `npm`, with the identity
  // token and nothing else, and no secret. It publishes the tarballs the build packed,
  // with no install script run.
  const { npm } = jobs;
  assert.equal(npm.environment, "npm");
  assert.equal(npm["runs-on"], "ubuntu-latest");
  assert.deepEqual(npm.permissions, { "id-token": "write" });
  assert.doesNotMatch(
    JSON.stringify(npm),
    /secrets\.|github\.token|NODE_AUTH_TOKEN/,
  );
  assert.deepEqual(
    npm.steps.map(({ uses }) => uses?.split("@")[0]),
    ["actions/setup-node", "actions/download-artifact", undefined],
  );
  assert.deepEqual(npm.steps[0].with, { "node-version": 26 });
  assert.deepEqual(npm.steps[1].with, {
    name: `${build.with.call}-npm`,
    path: "${{ runner.temp }}/npm",
  });
  assert.deepEqual(Object.keys(npm.steps[2].env).sort(), [
    "TRUSTED_NPM",
    "VERSION",
  ]);
  assert.equal(
    npm.steps[2].env.VERSION,
    "${{ needs.version.outputs.version }}",
  );
  const published = npm.steps[2].run.match(/npm publish .*$/gm);
  assert.deepEqual(published, [
    `npm publish --ignore-scripts --registry ${NPM_REGISTRY} "\${dist_tag[@]}" "$RUNNER_TEMP/npm/zeroae-zae-tunnel-$VERSION.tgz"`,
    `npm publish --ignore-scripts --registry ${NPM_REGISTRY} "\${dist_tag[@]}" "$RUNNER_TEMP/npm/zeroae-zae-tunnel-cdk-$VERSION.tgz"`,
  ]);
  // After the real deployment and the GitHub release (#257, decision 18); the handbook
  // waits for it, as for every other job.
  for (const gate of ["version", "deploy", "github-release"])
    assert.ok(before(jobs, "npm").has(gate), `npm does not wait for ${gate}`);

  // PyPI, signed in to as the release itself, as npm is (ADR-0001-010): the four wheels the
  // build made beside the binaries, and the source distribution, uploaded by twine of
  // the version that checked them (scripts/ci/check-python-dist.sh), which takes the
  // identity token when it is given no token, each with the attestation that
  // pypi-attestations signed with the same identity (#276).
  const { pypi } = jobs;
  assert.equal(pypi.environment, "pypi");
  assert.equal(pypi["runs-on"], "ubuntu-latest");
  assert.deepEqual(pypi.permissions, { "id-token": "write" });
  assert.doesNotMatch(
    JSON.stringify(pypi),
    /secrets\.|github\.token|TWINE_(USERNAME|PASSWORD)|--(username|password)/,
  );
  assert.deepEqual(
    pypi.steps.map(({ uses }) => uses?.split("@")[0]),
    [
      "actions/checkout",
      "actions/download-artifact",
      "actions/download-artifact",
      undefined,
      undefined,
    ],
  );
  // Of the repository, only the lists twine and pypi-attestations are installed from:
  // none of its code.
  assert.deepEqual(pypi.steps[0].with, {
    "sparse-checkout": `${TWINE_LIST}\n${ATTESTATIONS_LIST}\n`,
    "sparse-checkout-cone-mode": false,
    "persist-credentials": false,
  });
  assert.deepEqual(pypi.steps[1].with, {
    pattern: `${build.with.call}-program-*`,
    "merge-multiple": true,
    path: "${{ runner.temp }}/release",
  });
  assert.deepEqual(pypi.steps[2].with, {
    name: `${build.with.call}-sdist`,
    path: "${{ runner.temp }}/sdist",
  });
  // twine, and all it needs, from that list by hash: what checked the files uploads them.
  // pypi-attestations from its own list by hash, as twine is.
  assert.match(pypi.steps[3].run, TWINE_INSTALL);
  assert.match(pypi.steps[3].run, ATTESTATIONS_INSTALL);
  assert.match(read("scripts/ci/check-python-dist.sh"), TWINE_INSTALL);
  assert.equal(pypi.steps[4].env, undefined);
  assert.deepEqual(pypi.steps[4].run.match(/pypi-attestations sign .*$/gm), [
    `pypi-attestations sign "\${upload[@]}"`,
  ]);
  assert.deepEqual(pypi.steps[4].run.match(/twine upload .*$/gm), [
    `twine upload --non-interactive --skip-existing --attestations --repository-url ${PYPI_UPLOAD} "\${upload[@]}" "\${attestations[@]}"`,
  ]);
  for (const gate of ["version", "deploy", "github-release"])
    assert.ok(before(jobs, "pypi").has(gate), `pypi does not wait for ${gate}`);

  // The three registries side by side, each in an environment of its own, after the
  // GitHub release, and the handbook's archive, which tells a reader to install from
  // them, after all three (#257, decision 18).
  const registries = { "crates-io": "crates.io", npm: "npm", pypi: "pypi" };
  for (const [name, environment] of Object.entries(registries)) {
    assert.equal(jobs[name].environment, environment, name);
    assert.ok(
      before(jobs, name).has("github-release"),
      `${name} does not wait for the GitHub release`,
    );
    assert.ok(
      before(jobs, "handbook").has(name),
      `the handbook does not wait for ${name}`,
    );
    for (const other of Object.keys(registries))
      assert.ok(!before(jobs, name).has(other), `${name} waits for ${other}`);
  }
  // No step of any workflow that publishes reads a secret, nor does its job or its
  // workflow give it one: each registry takes the release's identity (ADR-0001-010).
  const publishes =
    /npm publish|twine upload|publish-crates\.sh|cargo publish|gh release (create|upload)/;
  for (const name of workflows) {
    const workflow = parse(read(`.github/workflows/${name}`));
    for (const [jobName, job] of Object.entries(workflow.jobs))
      for (const step of job.steps ?? [])
        if (publishes.test(step.run ?? ""))
          assert.doesNotMatch(
            JSON.stringify([workflow.env, job.env, step]),
            /secrets\./,
            `${name}: ${jobName} publishes with a secret`,
          );
  }

  // Each package is public, however it is published, and names no registry of its own.
  for (const name of ["zae-tunnel", "zae-tunnel-cdk"]) {
    const manifest = JSON.parse(read(`packages/${name}/package.json`));
    assert.deepEqual(manifest.publishConfig, { access: "public" }, name);
  }
  // A crate may go to crates.io and no other registry (Cargo.toml), and the crates go
  // there from the release's job of its own and nothing else.
  assert.match(read("Cargo.toml"), /^publish = \["crates-io"\]$/m);
  const crates = workflows.flatMap((name) =>
    Object.entries(parse(read(`.github/workflows/${name}`)).jobs)
      .filter(([, job]) =>
        (job.steps ?? []).some(({ run }) => run?.includes("publish-crates.sh")),
      )
      .map(([job]) => `${name}: ${job}`),
  );
  assert.deepEqual(crates, ["release.yml: crates-io"]);
  // No workflow runs `cargo publish` itself, publishes to any other registry, names
  // GitHub's npm registry, or asks to write packages, and only the release's PyPI job
  // uploads with twine, to PyPI.
  for (const name of workflows) {
    const text = read(`.github/workflows/${name}`);
    assert.doesNotMatch(
      text,
      /cargo publish|maturin (publish|upload)|gh-action-pypi-publish|test\.pypi\.org|pnpm publish|npm\.pkg\.github\.com|packages: *write/,
      name,
    );
    for (const line of text.match(/npm publish.*/g) ?? []) {
      assert.ok(
        line.includes(`--registry ${NPM_REGISTRY} `),
        `${name}: ${line}`,
      );
    }
    if (name !== "release.yml") assert.doesNotMatch(text, /twine/, name);
  }
  const twine = Object.entries(jobs).filter(([, job]) =>
    JSON.stringify(job).includes("twine"),
  );
  assert.deepEqual(
    twine.map(([job]) => job),
    ["pypi"],
  );
});

// The order of decision 4 of #257: each layer is built only on those before it.
const CRATES_IN_ORDER = [
  ["zae-tunnel-grant"],
  ["zae-tunnel-types", "zae-tunnel-core", "zae-tunnel-http"],
  ["zae-tunnel-native", "zae-tunnel-broker", "zae-tunnel-wasm"],
  ["zae-tunnel-agent", "zae-tunnel-client", "zae-tunnel-pairing"],
  ["zae-tunnel-issuer"],
  ["zae-tunnel", "zae-tunnel-python"],
].flat();

test("a job of the release itself publishes the thirteen crates to crates.io in the order of what each is built on, on GitHub's runner, in the environment crates.io, with the identity token and no secret (#257)", () => {
  const { jobs } = release();
  const job = jobs["crates-io"];
  assert.ok(job, "no job of the release publishes the crates");
  assert.equal(job.uses, undefined, "the crates' job is a called workflow");
  assert.equal(job["runs-on"], "ubuntu-latest");
  assert.equal(job.environment, "crates.io");
  assert.deepEqual(job.permissions, { contents: "read", "id-token": "write" });
  assert.doesNotMatch(JSON.stringify(job), /secrets\./);

  // After the real deployment and the GitHub release, and before the handbook.
  for (const gate of ["deploy", "github-release"])
    assert.ok(
      before(jobs, "crates-io").has(gate),
      `it does not wait for ${gate}`,
    );
  assert.ok(before(jobs, "handbook").has("crates-io"));

  // It takes the archives the build packed and built, and signs in as itself.
  const uses = job.steps.map(({ uses }) => uses?.split("@")[0]).filter(Boolean);
  assert.deepEqual(uses, [
    "actions/checkout",
    "actions/download-artifact",
    "rust-lang/crates-io-auth-action",
  ]);
  const download = job.steps.find(({ uses }) =>
    uses?.startsWith("actions/download-artifact@"),
  );
  assert.deepEqual(download.with, {
    name: `${jobs.build.with.call}-crates`,
    path: "${{ runner.temp }}/crates",
  });
  const auth = job.steps.find(({ uses }) =>
    uses?.startsWith("rust-lang/crates-io-auth-action@"),
  );
  const publish = job.steps.at(-1);
  assert.deepEqual(publish.env, {
    CARGO_REGISTRY_TOKEN: `\${{ steps.${auth.id}.outputs.token }}`,
  });
  const [script, folder, ...order] = publish.run.trim().split(/\s+/);
  assert.equal(script, "scripts/ci/publish-crates.sh");
  assert.equal(folder, '"$RUNNER_TEMP/crates"');
  assert.deepEqual(order, CRATES_IN_ORDER);

  // Every crate after what it is built on in the workspace, which crates.io asks to
  // find there already; Cargo drops a dev-dependency that names no version, and an
  // earlier release that a test runs is one crates.io already has.
  const { packages } = JSON.parse(
    run("cargo", "metadata", "--no-deps", "--locked", "--format-version", "1"),
  );
  for (const { name, dependencies } of packages.filter(({ name }) =>
    order.includes(name),
  ))
    for (const dependency of dependencies)
      if (
        order.includes(dependency.name) &&
        dependency.req !== "*" &&
        !releasedFixture(dependency)
      )
        assert.ok(
          order.indexOf(dependency.name) < order.indexOf(name),
          `${name} comes before ${dependency.name}, which it is built on`,
        );
});

/**
 * A workspace of stand-ins in a new folder, `low` and `high` that asks for it at exactly
 * the version, and a member that is not published, with the release's crates scripts;
 * stand-ins for `cargo publish` and for crates.io's answer to `curl`, which print what
 * they were given; and `run(script, ...args)`, which runs a script of the stand-in's
 * with them, offline.
 */
function standInCrates(t) {
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-crates-io-"));
  t.after(() => rmSync(folder, { recursive: true }));
  const repository = join(folder, "repository");
  const crate = (path, manifest, lib = "") => {
    mkdirSync(join(repository, path, "src"), { recursive: true });
    writeFileSync(
      join(repository, path, "Cargo.toml"),
      `[package]\nversion = "1.2.3"\nedition = "2024"\nlicense = "MIT"\ndescription = "d"\n${manifest}`,
    );
    writeFileSync(join(repository, path, "src/lib.rs"), lib);
  };
  mkdirSync(join(repository, "scripts/ci"), { recursive: true });
  for (const path of [
    "scripts/ci/release-crates.sh",
    "scripts/ci/publish-crates.sh",
    "rust-toolchain.toml",
  ])
    copyFileSync(join(root, path), join(repository, path));
  writeFileSync(
    join(repository, "Cargo.toml"),
    '[workspace]\nmembers = ["crates/*", "example"]\nresolver = "3"\n',
  );
  crate("crates/low", 'name = "low"\n', "pub fn low() -> u8 {\n    1\n}\n");
  crate(
    "crates/high",
    'name = "high"\n[dependencies]\nlow = { path = "../low", version = "=1.2.3" }\n',
    "pub fn high() -> u8 {\n    low::low()\n}\n",
  );
  crate("example", 'name = "example"\npublish = false\n');
  const env = { ...process.env, CARGO_NET_OFFLINE: "true" };
  execFileSync("cargo", ["generate-lockfile"], { cwd: repository, env });

  // `cargo publish` prints what it was given, and every other command is Cargo's own. The
  // registry has each crate that THERE names, at any version.
  const tools = join(folder, "tools");
  mkdirSync(tools);
  const cargo = execFileSync("bash", ["-c", "command -v cargo"], {
    encoding: "utf8",
  }).trim();
  writeFileSync(
    join(tools, "cargo"),
    `#!/usr/bin/env bash\nif [[ "$1" == publish ]]; then printf '%s|' cargo "$@"; echo; exit 0; fi\nexec ${JSON.stringify(cargo)} "$@"\n`,
    { mode: 0o755 },
  );
  writeFileSync(
    join(tools, "curl"),
    `#!/usr/bin/env bash\nurl="\${@: -1}"; name="\${url#*/api/v1/crates/}"; name="\${name%%/*}"\nif [[ " $THERE " == *" $name "* ]]; then echo 200; else echo 404; fi\n`,
    { mode: 0o755 },
  );
  return {
    repository,
    // The crates the stand-in published, in order, packed again with no build, by one
    // `cargo publish`, which packs them together as the check packed them, and uploads
    // each after what it is built on.
    published: (stdout) => {
      const lines = stdout
        .split("\n")
        .filter((line) => line.startsWith("cargo|publish|"));
      assert.ok(lines.length <= 1, `more than one cargo publish:\n${stdout}`);
      return lines.flatMap((line) => {
        assert.match(line, /\|--no-verify\|/);
        return [...line.matchAll(/\|--package=([^|]+)/g)].map(
          ([, name]) => name,
        );
      });
    },
    write: (path, text) => writeFileSync(join(repository, path), text),
    run: (script, args, there = "") =>
      spawnSync("bash", [script, ...args], {
        cwd: repository,
        env: { ...env, PATH: `${tools}:${env.PATH}`, THERE: there },
        encoding: "utf8",
      }),
    archives: join(folder, "archives"),
  };
}

test("the crates' job builds nothing, and publishes only crates whose packed contents are those the build packed and built (#257, decision 16)", (t) => {
  const crates = standInCrates(t);
  const built = crates.run("scripts/ci/release-crates.sh", [crates.archives]);
  assert.equal(built.status, 0, built.stderr);
  rmSync(join(crates.repository, "target"), { recursive: true });

  // The same contents: each is published, in the order given, with no build.
  const same = crates.run("scripts/ci/publish-crates.sh", [
    crates.archives,
    "low",
    "high",
  ]);
  assert.equal(same.status, 0, same.stderr);
  assert.deepEqual(crates.published(same.stdout), ["low", "high"]);
  const outputs = execFileSync("find", ["target", "-name", "debug"], {
    cwd: crates.repository,
    encoding: "utf8",
  });
  assert.equal(outputs, "", "the crates' job built a crate");

  // Others: nothing is published, the first crate's either.
  crates.write("crates/high/src/lib.rs", "pub fn high() -> u8 {\n    2\n}\n");
  const other = crates.run("scripts/ci/publish-crates.sh", [
    crates.archives,
    "low",
    "high",
  ]);
  assert.notEqual(other.status, 0, other.stdout);
  assert.doesNotMatch(other.stdout, /cargo\|publish/);
  assert.match(other.stderr, /high-1\.2\.3.*src\/lib\.rs/s);
});

test("the crates' job run again after it stopped partway skips each crate whose version crates.io has, and publishes the rest (#257, decision 19)", (t) => {
  const crates = standInCrates(t);
  const built = crates.run("scripts/ci/release-crates.sh", [crates.archives]);
  assert.equal(built.status, 0, built.stderr);

  // A run that stopped after the first: a registry refuses a version twice.
  const again = crates.run(
    "scripts/ci/publish-crates.sh",
    [crates.archives, "low", "high"],
    "low",
  );
  assert.equal(again.status, 0, again.stderr);
  assert.deepEqual(crates.published(again.stdout), ["high"]);
  assert.match(again.stdout, /low 1\.2\.3 is on crates\.io already/);

  // And one that stopped after the last publishes nothing.
  const done = crates.run(
    "scripts/ci/publish-crates.sh",
    [crates.archives, "low", "high"],
    "low high",
  );
  assert.equal(done.status, 0, done.stderr);
  assert.deepEqual(crates.published(done.stdout), []);
});

test("a wheel whose platform tag PyPI would not take, or a Linux wheel with no manylinux tag, fails the release build (#257, decision 9)", (t) => {
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-wheel-tags-"));
  t.after(() => rmSync(folder, { recursive: true }));
  // The check reads a wheel's tags from its name, as PyPI does.
  const check = (...names) => {
    for (const name of names) writeFileSync(join(folder, name), "");
    return spawnSync(
      "python3",
      [
        "-I",
        join(root, "scripts/ci/check_wheel_tags.py"),
        ...names.map((name) => join(folder, name)),
      ],
      { encoding: "utf8" },
    );
  };
  const wheel = (platform) => `zae_tunnel-1.2.3-cp310-abi3-${platform}.whl`;
  const taken = check(
    wheel("manylinux_2_34_x86_64"),
    wheel("manylinux_2_34_aarch64"),
    wheel("manylinux_2_17_x86_64.manylinux2014_x86_64"),
    wheel("macosx_11_0_arm64"),
    wheel("win_amd64"),
    "zae_tunnel-1.2.3rc1-cp310-abi3-manylinux_2_34_x86_64.whl",
    "zae_tunnel-1.2.3.tar.gz",
  );
  assert.equal(taken.status, 0, taken.stdout + taken.stderr);
  for (const platform of [
    "linux_x86_64",
    "linux_aarch64",
    "musllinux_1_2_x86_64",
    "manylinux_2_34_x86_64.linux_x86_64",
    "macosx_11_0_arm",
    "win_x64",
    "manylinux_2_34",
  ]) {
    const refused = check(wheel(platform), wheel("win_amd64"));
    assert.equal(refused.status, 1, platform);
    assert.match(
      refused.stdout,
      new RegExp(`^::error::.*${wheel(platform).replaceAll(".", "\\.")}`, "m"),
    );
    assert.doesNotMatch(refused.stdout, /win_amd64/, platform);
  }
  const unnamed = check("zae_tunnel-cp310-abi3-win_amd64.whl");
  assert.equal(unnamed.status, 1, unnamed.stdout);
});

test("the release build refuses an npm tarball that is not public, names a registry of GitHub's, or carries another version than the declared one", (t) => {
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-npm-check-"));
  t.after(() => rmSync(folder, { recursive: true }));
  // A tarball as npm packs it, under `package/`, of a manifest and a README, each in a
  // folder of its own.
  let packed = 0;
  const pack = (file, manifest, readme = "# A package\n") => {
    packed += 1;
    const tree = join(folder, String(packed));
    mkdirSync(join(tree, "package"), { recursive: true });
    writeFileSync(
      join(tree, "package/package.json"),
      JSON.stringify(manifest, null, 2),
    );
    writeFileSync(join(tree, "package/README.md"), readme);
    run("tar", "-czf", join(tree, file), "-C", tree, "package");
    return join(tree, file);
  };
  const check = (...tarballs) =>
    spawnSync(
      process.execPath,
      [join(root, "scripts/ci/check-npm-tarballs.mjs"), ...tarballs],
      { encoding: "utf8" },
    );
  const manifest = (name, changes = {}) => ({
    name: `@zeroae/${name}`,
    version: declaredVersion,
    publishConfig: { access: "public" },
    ...changes,
  });
  const fine = pack(
    `zeroae-zae-tunnel-${declaredVersion}.tgz`,
    manifest("zae-tunnel"),
  );
  const taken = check(
    fine,
    pack(
      `zeroae-zae-tunnel-cdk-${declaredVersion}.tgz`,
      manifest("zae-tunnel-cdk"),
    ),
  );
  assert.equal(taken.status, 0, taken.stdout + taken.stderr);

  const github = "https://npm.pkg.github.com";
  const refused = {
    "no access": manifest("zae-tunnel", { publishConfig: undefined }),
    restricted: manifest("zae-tunnel", {
      publishConfig: { access: "restricted" },
    }),
    "GitHub's registry": manifest("zae-tunnel", {
      publishConfig: { access: "public", registry: github },
    }),
    "another registry": manifest("zae-tunnel", {
      publishConfig: { access: "public", registry: "https://example.com" },
    }),
    "another version": manifest("zae-tunnel", { version: "0.0.0" }),
  };
  for (const [what, changed] of Object.entries(refused)) {
    const tarball = pack(
      `zeroae-zae-tunnel-${declaredVersion}.tgz`,
      JSON.parse(JSON.stringify(changed)),
    );
    const result = check(tarball);
    assert.equal(result.status, 1, `${what}: ${result.stdout}`);
    assert.match(result.stdout, /^::error::.*zeroae-zae-tunnel-/m, what);
  }
  // A file that tells a reader to install from GitHub's registry.
  const told = check(
    pack(
      `zeroae-zae-tunnel-${declaredVersion}.tgz`,
      manifest("zae-tunnel"),
      `@zeroae:registry=${github}\n`,
    ),
  );
  assert.equal(told.status, 1, told.stdout);
  assert.match(told.stdout, /^::error::.*README\.md.*npm\.pkg\.github\.com/m);
  // A tarball whose name is not the one the release publishes it by.
  const misnamed = check(
    pack(
      `zeroae-zae-tunnel-cdk-${declaredVersion}.tgz`,
      manifest("zae-tunnel"),
    ),
  );
  assert.equal(misnamed.status, 1, misnamed.stdout);
  // Each problem is told, and only the bad tarball's.
  const both = check(
    fine,
    pack(
      "zeroae-zae-tunnel-cdk-0.0.0.tgz",
      manifest("zae-tunnel-cdk", {
        version: "0.0.0",
        publishConfig: undefined,
      }),
    ),
  );
  assert.equal(both.status, 1);
  assert.equal(both.stdout.match(/^::error::/gm)?.length, 2, both.stdout);
  assert.doesNotMatch(both.stdout, new RegExp(fine.replaceAll(".", "\\.")));
  assert.notEqual(check().status, 0);
});

test("a pre-release is marked as one on its GitHub release and on the public npm registry", (t) => {
  const { jobs } = release();
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-prerelease-"));
  t.after(() => rmSync(folder, { recursive: true }));
  // Each command that publishes, run with stand-ins that print what they were given,
  // npm's of the version the job needs.
  for (const tool of ["gh", "npm"]) {
    writeFileSync(
      join(folder, tool),
      // Nothing is published yet: each asks the registry first.
      `#!/usr/bin/env bash\n[[ "$1" != --version ]] || { echo "${jobs.npm.steps[2].env.TRUSTED_NPM}"; exit 0; }\n[[ " $* " != *" view "* ]] || exit 1\nprintf '%s|' ${tool} "$@"; echo\n`,
      { mode: 0o755 },
    );
  }
  const runStep = (step, env) =>
    spawnSync("bash", ["-eo", "pipefail", "-c", step.run], {
      env: {
        PATH: `${folder}:${process.env.PATH}`,
        RUNNER_TEMP: "/runner",
        ...env,
      },
      encoding: "utf8",
    });
  for (const [version, prerelease] of [
    ["1.2.3", false],
    ["1.2.3-rc.1", true],
  ]) {
    const github = runStep(jobs["github-release"].steps[1], {
      TAG: `v${version}`,
      REPOSITORY: "o/r",
    });
    assert.equal(github.status, 0, github.stderr);
    assert.equal(
      github.stdout.includes("|--prerelease|"),
      prerelease,
      github.stdout,
    );
    const npm = runStep(jobs.npm.steps[2], { VERSION: version });
    assert.equal(npm.status, 0, npm.stderr);
    const lines = npm.stdout.trim().split("\n");
    assert.equal(lines.length, 2);
    for (const line of lines) {
      assert.ok(line.includes(`|--registry|${NPM_REGISTRY}|`), line);
      // npm refuses a pre-release with no tag, and `latest` would point at it.
      assert.equal(line.includes("|--tag|next|"), prerelease, line);
    }
  }
});

test("a release's GitHub release has the notes kept for its version in release-notes/ before the generated ones, a pre-release has its release's, a version with none has the generated ones alone, and a listing that fails makes no release (#383)", (t) => {
  const step = release().jobs["github-release"].steps[1];
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-release-notes-"));
  t.after(() => rmSync(folder, { recursive: true }));
  // A gh with no release yet, which lists the folder and gives a file of it as GitHub's
  // contents API does, at the tag alone, and prints every other command it is given.
  writeFileSync(
    join(folder, "gh"),
    `#!/usr/bin/env bash
[[ " $* " != *" view "* ]] || exit 1
if [[ "$1" == api ]]; then
  case " $* " in
    *" -H Accept: application/vnd.github.raw repos/o/r/contents/release-notes/$STAND_IN_FILE?ref=$TAG "*)
      echo "the notes of $STAND_IN_FILE, see https://zeroae.github.io/zae-tunnel/0.2.0/sign-in/ and https://zeroae.github.io/zae-tunnel/0.2.0-rc.9/"; exit 0 ;;
    *" repos/o/r/contents/release-notes?ref=$TAG "*)
      [[ -z "$STAND_IN_FAILS" ]] || exit 1
      printf '%s\\n' $STAND_IN_LISTED; exit 0 ;;
  esac
  exit 1
fi
printf '%s|' gh "$@"; echo
`,
    { mode: 0o755 },
  );
  const runner = join(folder, "runner");
  // GitHub runs a step with no shell named as `bash -e`, with no pipefail.
  const create = (tag, file, listed, fails = "") => {
    rmSync(runner, { recursive: true, force: true });
    mkdirSync(runner);
    return spawnSync("bash", ["-e", "-c", step.run], {
      env: {
        PATH: `${folder}:${process.env.PATH}`,
        RUNNER_TEMP: runner,
        REPOSITORY: "o/r",
        TAG: tag,
        STAND_IN_FILE: file,
        STAND_IN_LISTED: listed,
        STAND_IN_FAILS: fails,
      },
      encoding: "utf8",
    });
  };
  const given = (stdout) =>
    /^gh\|release\|create\|.*$/m.exec(stdout)?.[0].split("|") ?? [];

  for (const tag of ["v0.2.0", "v0.2.0-rc.1"]) {
    const made = create(tag, "0.2.0.md", "0.1.5.md 0.2.0.md");
    assert.equal(made.status, 0, made.stderr);
    const args = given(made.stdout);
    assert.ok(args.includes("--generate-notes"), made.stdout);
    const file = args[args.indexOf("--notes-file") + 1];
    assert.ok(args.includes("--notes-file"), made.stdout);
    // A link to the handbook of the notes' version is to the tag's own, which is where a
    // pre-release's handbook is archived; any other address is left as it is.
    assert.equal(
      readFileSync(file, "utf8"),
      `the notes of 0.2.0.md, see https://zeroae.github.io/zae-tunnel/${tag.slice(1)}/sign-in/ and https://zeroae.github.io/zae-tunnel/0.2.0-rc.9/\n`,
    );
    assert.equal(args.includes("--prerelease"), tag.includes("-"));
  }

  // A version with no file of its own, a patch of one that has among them.
  const none = create("v0.2.1", "0.2.1.md", "0.2.0.md");
  assert.equal(none.status, 0, none.stderr);
  assert.ok(given(none.stdout).includes("--generate-notes"), none.stdout);
  assert.ok(!given(none.stdout).includes("--notes-file"), none.stdout);

  // Whether there are notes is not known: no release is made without them, and the job
  // is run again.
  const unknown = create("v0.2.0", "0.2.0.md", "0.2.0.md", "1");
  assert.notEqual(unknown.status, 0);
  assert.deepEqual(given(unknown.stdout), []);

  // The folder holds notes by their version alone, which is how the step finds them, and
  // the developer page says where they go.
  const kept = readdirSync(join(root, "release-notes"));
  assert.ok(kept.length > 0, "release-notes/ holds no notes");
  for (const name of kept) assert.match(name, /^\d+\.\d+\.\d+\.md$/);
  assert.match(
    read("docs/develop.md"),
    /`release-notes\/X\.Y\.Z\.md`[^\n]*before the notes GitHub generates/,
  );
});

test("the npm job publishes nothing with an npm too old to sign in as the release (#257, decision 15)", (t) => {
  const step = release().jobs.npm.steps[2];
  const minimum = step.env.TRUSTED_NPM;
  const parts = (version) => version.split(".").map(Number);
  // npm signs in with the identity token from 11.5.1 on
  // (https://docs.npmjs.com/trusted-publishers).
  const [major, minor, patch] = parts(minimum);
  assert.ok(
    major > 11 || (major === 11 && (minor > 5 || (minor === 5 && patch >= 1))),
    `the job takes npm ${minimum}, older than trusted publishing needs`,
  );
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-npm-version-"));
  t.after(() => rmSync(folder, { recursive: true }));
  // An npm of the version asked for, with nothing published yet, that prints each
  // command it was given.
  writeFileSync(
    join(folder, "npm"),
    `#!/usr/bin/env bash\n[[ "$1" != --version ]] || { echo "$STAND_IN_VERSION"; exit 0; }\n[[ "$1" != view ]] || exit 1\nprintf '%s|' npm "$@"; echo\n`,
    { mode: 0o755 },
  );
  const publish = (version) =>
    spawnSync("bash", ["-eo", "pipefail", "-c", step.run], {
      env: {
        PATH: `${folder}:${process.env.PATH}`,
        RUNNER_TEMP: "/runner",
        VERSION: "1.2.3",
        TRUSTED_NPM: minimum,
        STAND_IN_VERSION: version,
      },
      encoding: "utf8",
    });
  const older = [
    patch > 0 ? `${major}.${minor}.${patch - 1}` : `${major}.${minor - 1}.99`,
    `${major - 1}.99.99`,
    "10.9.2",
  ];
  for (const version of older) {
    const refused = publish(version);
    assert.equal(refused.status, 1, version);
    assert.doesNotMatch(refused.stdout, /\|publish\|/, version);
    assert.match(
      refused.stdout,
      new RegExp(
        `^::error::.*${version}.*${minimum.replaceAll(".", "\\.")}`,
        "m",
      ),
    );
  }
  // As numbers, not as text: 11.10.0 is newer than 11.5.1.
  for (const version of [
    minimum,
    `${major}.${minor}.${patch + 1}`,
    `${major}.${minor + 5}.0`,
    `${major + 1}.0.0`,
  ]) {
    const taken = publish(version);
    assert.equal(taken.status, 0, `${version}: ${taken.stdout}${taken.stderr}`);
    assert.equal(taken.stdout.match(/^npm\|publish\|/gm)?.length, 2, version);
  }
});

test("the release's last step adds its handbook to the archive, after everything else has passed", () => {
  const { jobs } = release();
  const { handbook } = jobs;
  assert.equal(handbook.uses, "./.github/workflows/handbook.yml");
  assert.deepEqual(handbook.with, {
    version: "${{ needs.version.outputs.version }}",
  });
  // Every other job of the release first, so that a release that fails archives no
  // handbook (ADR-0001-008, decision 5), and nothing after it but the job that starts
  // main's deploy of the test deployment again (#248), which publishes nothing.
  const others = Object.keys(jobs).filter(
    (name) => !["handbook", "test-deployment-back"].includes(name),
  );
  assert.deepEqual([...before(jobs, "handbook")].sort(), others.sort());
  for (const name of others)
    assert.ok(!before(jobs, name).has("handbook"), name);
  // What the archive's jobs ask for, which a caller grants or GitHub refuses the run:
  // the push to gh-pages, which Pages serves (handbook.yml), and nothing else.
  const asked = {};
  for (const job of Object.values(archive().jobs))
    Object.assign(asked, job.permissions);
  assert.deepEqual(handbook.permissions, asked);
  assert.deepEqual(asked, { contents: "write" });
});

/**
 * The legs of a job of a workflow that a call gives `inputs`: one for each combination of
 * its matrix's values, each as the call's inputs make it.
 */
const legsOfCall = (job, inputs) =>
  combinations(
    Object.fromEntries(
      Object.entries(job.strategy?.matrix ?? {}).map(([name, values]) => [
        name,
        typeof values === "string" ? evaluate(values, { inputs }) : values,
      ]),
    ),
  );

test("every artifact of a release's run has a name of its own, across the workflows it calls and the legs of their jobs, and each call downloads its own", () => {
  const names = [];
  let legs = 0;
  for (const [name, job] of Object.entries(release().jobs)) {
    if (!job.uses) continue;
    const called = parse(read(job.uses.slice(2)));
    const inputs = Object.fromEntries(
      Object.entries(called.on.workflow_call?.inputs ?? {}).map(
        ([input, { default: value }]) => [input, job.with?.[input] ?? value],
      ),
    );
    const uploaded = new Set();
    const downloaded = [];
    for (const inner of Object.values(called.jobs)) {
      for (const matrix of legsOfCall(inner, inputs)) {
        legs += 1;
        for (const step of inner.steps ?? []) {
          const artifact = /^actions\/(upload|download)-artifact@/.exec(
            step.uses ?? "",
          )?.[1];
          if (!artifact || !step.with?.name) continue;
          const value = step.with.name.replace(/\$\{\{.*?\}\}/g, (part) =>
            evaluate(part, { matrix, inputs }),
          );
          // A run refuses a second artifact of one name.
          if (artifact === "upload") {
            names.push(value);
            uploaded.add(value);
          } else downloaded.push(value);
        }
      }
    }
    for (const value of downloaded)
      assert.ok(
        uploaded.has(value),
        `${name} downloads ${value}, which its call does not upload`,
      );
  }
  assert.ok(legs > 0);
  assert.deepEqual(
    names.filter((value, index) => names.indexOf(value) !== index),
    [],
  );
  // The examples' programs, one artifact for each system.
  for (const system of ["linux", "windows", "macos"])
    assert.ok(names.includes(`examples-${system}`), system);
});

test("a release whose publishing failed partway finishes when its job runs again", (t) => {
  const { jobs } = release();
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-rerun-"));
  t.after(() => rmSync(folder, { recursive: true }));
  // Stand-ins that say the release, and the first package's version on the public npm
  // registry, already exist, as a run that failed after them leaves them, and print each
  // command they were given.
  writeFileSync(
    join(folder, "gh"),
    `#!/usr/bin/env bash\n[[ "$2" != view ]] || exit 0\nprintf '%s|' gh "$@"; echo\n`,
    { mode: 0o755 },
  );
  writeFileSync(
    join(folder, "npm"),
    `#!/usr/bin/env bash\n[[ "$1" != --version ]] || { echo "${jobs.npm.steps[2].env.TRUSTED_NPM}"; exit 0; }\nif [[ "$1" == view ]]; then [[ "$2" != @zeroae/zae-tunnel@* || " $* " != *" --registry ${NPM_REGISTRY} "* ]] || echo "\${2##*@}"; exit 0; fi\nprintf '%s|' npm "$@"; echo\n`,
    { mode: 0o755 },
  );
  const runStep = (step, env) =>
    spawnSync("bash", ["-eo", "pipefail", "-c", step.run], {
      env: {
        PATH: `${folder}:${process.env.PATH}`,
        RUNNER_TEMP: "/runner",
        ...env,
      },
      encoding: "utf8",
    });

  const github = runStep(jobs["github-release"].steps[1], {
    TAG: "v1.2.3",
    REPOSITORY: "o/r",
  });
  assert.equal(github.status, 0, github.stderr);
  assert.doesNotMatch(github.stdout, /\|release\|create\|/);
  assert.match(
    github.stdout,
    /^gh\|release\|upload\|v1\.2\.3\|--repo\|o\/r\|--clobber\|\/runner\/release\/\*\|$/m,
  );

  const npm = runStep(jobs.npm.steps[2], { VERSION: "1.2.3" });
  assert.equal(npm.status, 0, npm.stderr);
  const published = npm.stdout
    .split("\n")
    .filter((line) => line.startsWith("npm|publish|"));
  assert.equal(published.length, 1, npm.stdout);
  assert.match(published[0], /zeroae-zae-tunnel-cdk-1\.2\.3\.tgz\|$/);
});

test("the PyPI job signs and uploads the wheels and the source distribution that PyPI does not list, each with its attestation, and run again after it stopped partway, only the rest (#257, decision 19; #276)", (t) => {
  const step = release().jobs.pypi.steps.find(({ run }) =>
    run?.includes("twine upload"),
  );
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-pypi-"));
  t.after(() => rmSync(folder, { recursive: true }));
  // What the build made: each platform's wheel beside its program's archive, and the
  // source distribution (scripts/ci/release-program.sh, scripts/ci/release-sdist.sh).
  const runner = join(folder, "runner");
  const wheels = [
    "manylinux_2_28_x86_64",
    "manylinux_2_28_aarch64",
    "macosx_11_0_arm64",
    "win_amd64",
  ].map((platform) => `zae_tunnel-1.2.3-cp310-abi3-${platform}.whl`);
  const sdist = "zae_tunnel-1.2.3.tar.gz";
  mkdirSync(join(runner, "release"), { recursive: true });
  mkdirSync(join(runner, "sdist"));
  for (const name of [
    ...wheels,
    "zae-tunnel-1.2.3-x86_64-unknown-linux-gnu.tar.gz",
    "zae-tunnel-1.2.3-x86_64-pc-windows-msvc.zip",
  ])
    writeFileSync(join(runner, "release", name), "");
  writeFileSync(join(runner, "sdist", sdist), "");

  // A curl that answers PyPI's index of the project as the stand-in is told to, with
  // the files of the project's JSON page (PEP 691), a pypi-attestations that prints what
  // it was given and writes each file's attestation beside it, as the real one does
  // (pypi_attestations/_cli.py, 0.0.32: `<file>.publish.attestation`), or fails when told
  // to, and a twine that prints what it was given and, as twine 7.0.0 does with
  // `--attestations`, takes a file's attestations only from the files it is given
  // (`*.*.attestation` whose name starts with the file's, twine/commands/__init__.py,
  // `_split_inputs`), and refuses a file with none.
  const bin = join(folder, "bin");
  mkdirSync(bin);
  writeFileSync(
    join(bin, "curl"),
    `#!/usr/bin/env bash
out="" url="" json=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --output) out="$2"; shift ;;
    --header) [[ "$2" != "Accept: application/vnd.pypi.simple.v1+json" ]] || json=1; shift ;;
    --write-out) shift ;;
    -*) ;;
    *) url="$1" ;;
  esac
  shift
done
[[ "$url" == https://pypi.org/simple/zae-tunnel/ && -n "$json" ]] || { echo "curl: $url" >&2; exit 9; }
[[ -z "$STAND_IN_FILES" ]] || printf '{"meta":{"api-version":"1.1"},"name":"zae-tunnel","files":[%s]}' "$STAND_IN_FILES" >"$out"
printf '%s' "$STAND_IN_STATUS"
`,
    { mode: 0o755 },
  );
  writeFileSync(
    join(bin, "pypi-attestations"),
    `#!/usr/bin/env bash
printf '%s|' pypi-attestations "$@"; echo
[[ -z "$STAND_IN_SIGN_FAILS" ]] || { echo "Failed to sign" >&2; exit 1; }
[[ "$1" == sign ]] || exit 9
shift
for file in "$@"; do echo attested >"$file.publish.attestation"; done
`,
    { mode: 0o755 },
  );
  writeFileSync(
    join(bin, "twine"),
    `#!/usr/bin/env bash
printf '%s|' twine "$@"; echo
for file in "$@"; do
  [[ "$file" != -* && "$file" != *.*.attestation && -f "$file" ]] || continue
  given=""
  for other in "$@"; do
    [[ "$other" != "$file.publish.attestation" || ! -f "$other" ]] || given=1
  done
  [[ -n "$given" ]] || { echo "twine: $file has no associated attestations" >&2; exit 7; }
done
`,
    { mode: 0o755 },
  );
  const upload = (status, there = [], signFails = "") => {
    // A fresh runner each run, as GitHub gives a job run again: no attestation is left.
    for (const kind of ["release", "sdist"])
      for (const name of readdirSync(join(runner, kind)))
        if (name.endsWith(".publish.attestation"))
          rmSync(join(runner, kind, name));
    return spawnSync("bash", ["-eo", "pipefail", "-c", step.run], {
      env: {
        PATH: `${bin}:${process.env.PATH}`,
        RUNNER_TEMP: runner,
        STAND_IN_SIGN_FAILS: signFails,
        STAND_IN_STATUS: String(status),
        STAND_IN_FILES: there
          .map((filename) => JSON.stringify({ filename, url: filename }))
          .join(","),
      },
      encoding: "utf8",
    });
  };
  // What twine uploaded, after pypi-attestations signed exactly those files.
  const uploaded = (run) => {
    const signs = run.stdout.match(/^pypi-attestations\|.*$/gm) ?? [];
    const lines = run.stdout.match(/^twine\|.*$/gm) ?? [];
    assert.ok(lines.length <= 1, run.stdout);
    if (lines.length === 0) return [];
    assert.equal(signs.length, 1, run.stdout);
    assert.ok(
      run.stdout.indexOf(signs[0]) < run.stdout.indexOf(lines[0]),
      run.stdout,
    );
    const prefix = `twine|upload|--non-interactive|--skip-existing|--attestations|--repository-url|${PYPI_UPLOAD}|`;
    assert.ok(lines[0].startsWith(prefix), lines[0]);
    const given = lines[0].slice(prefix.length).split("|").slice(0, -1);
    const files = given.filter((path) => !path.endsWith(".attestation"));
    // The files signed are the files uploaded, each with its own attestation and no other.
    assert.deepEqual(
      signs[0].slice("pypi-attestations|sign|".length).split("|").slice(0, -1),
      files,
      run.stdout,
    );
    assert.deepEqual(
      given.filter((path) => path.endsWith(".attestation")).sort(),
      files.map((path) => `${path}.publish.attestation`).sort(),
      run.stdout,
    );
    return files.map((path) => path.replace(`${runner}/`, "")).sort();
  };
  const every = [...wheels.map((name) => `release/${name}`), `sdist/${sdist}`];

  // The first run: the project is not on PyPI yet, and every file goes, and no archive
  // of the program.
  const first = upload(404);
  assert.equal(first.status, 0, first.stderr);
  assert.deepEqual(uploaded(first), every.sort());

  // Run again after it stopped with the source distribution and one wheel there, as
  // they are listed, beside an older release's: the rest go.
  const again = upload(200, ["zae_tunnel-1.2.2.tar.gz", sdist, wheels[1]]);
  assert.equal(again.status, 0, again.stderr);
  assert.deepEqual(
    uploaded(again),
    [wheels[0], wheels[2], wheels[3]].map((name) => `release/${name}`).sort(),
  );

  // With every file there, nothing is signed or uploaded, and the job passes.
  const done = upload(200, [...wheels, sdist]);
  assert.equal(done.status, 0, done.stderr);
  assert.deepEqual(uploaded(done), []);
  assert.doesNotMatch(done.stdout, /^pypi-attestations\|/m);

  // A file that cannot be signed is not uploaded: the job stops before twine, and a
  // run again signs and uploads it, as above.
  const unsigned = upload(404, [], "1");
  assert.equal(unsigned.status, 1, unsigned.stdout);
  assert.doesNotMatch(unsigned.stdout, /^twine\|/m);

  // PyPI answers neither: the job stops before it uploads anything.
  const refused = upload(503);
  assert.equal(refused.status, 1, refused.stdout);
  assert.deepEqual(uploaded(refused), []);
  assert.match(refused.stdout, /^::error::PyPI answered 503 /m);
});

test("every pull request's dry run of the release build installs pypi-attestations from its list, as the release's PyPI job does, on the same runner, so a list that would not install fails before a tag (#276)", () => {
  const job = releaseBuild().jobs["python-sdist"];
  const { pypi } = release().jobs;
  assert.equal(job["runs-on"], pypi["runs-on"]);
  const install = job.steps.find(({ run }) =>
    ATTESTATIONS_INSTALL.test(run ?? ""),
  );
  assert.ok(
    install,
    "the dry run does not install pypi-attestations from its list",
  );
  assert.match(install.run, /pypi-attestations"? --version$/m);
  // Installed as the release installs it: a virtual environment of python3's.
  const venv = (run) => /python3 -m venv "([^"]+)"/.exec(run)?.[1];
  assert.ok(venv(install.run), install.run);
  assert.ok(
    pypi.steps.some(({ run }) => venv(run ?? "")),
    "the PyPI job installs into no virtual environment",
  );
});

test("twine and pypi-attestations, and everything each needs, are installed by their hashes from a list each, so a release runs nothing beside PyPI's identity that the repository did not name (#257, decision 16; #276)", () => {
  for (const [list, tool] of [
    [TWINE_LIST, "twine"],
    [ATTESTATIONS_LIST, "pypi-attestations"],
  ]) {
    const lines = read(list)
      .replace(/\\\n/g, " ")
      .split("\n")
      .filter((line) => line.trim() && !line.trim().startsWith("#"));
    const names = [];
    for (const line of lines) {
      const pin = /^([A-Za-z0-9._-]+)==(\S+)/.exec(line.trim());
      assert.ok(pin, `${list} names ${line.trim()} at no exact version`);
      assert.match(line, /--hash=sha256:[0-9a-f]{64}/, `${pin[1]} has no hash`);
      names.push(pin[1]);
    }
    assert.ok(names.includes(tool), `${list} does not name ${tool}`);
  }
});

test("every pull request and every release checks Cargo.lock against RustSec's advisories, and a warning fails it too (#241)", () => {
  const checks = parse(read(".github/workflows/checks.yml"));
  assert.ok("pull_request" in checks.on);
  assert.ok("workflow_call" in checks.on);
  assert.equal(release().jobs.checks.uses, "./.github/workflows/checks.yml");

  const { advisories } = checks.jobs;
  assert.ok(advisories, "no job checks the advisories");
  // On the tag the release calls the checks on, too.
  assert.equal(advisories.if, undefined);
  const runs = advisories.steps.map(({ run }) => run);
  const install = runs.indexOf("scripts/ci/install-cargo-audit.sh");
  const audit = runs.indexOf("cargo-audit audit --deny warnings");
  assert.notEqual(install, -1, "the job installs no pinned cargo-audit");
  assert.ok(audit > install, "the job does not audit with warnings denied");
});

test("every advisory the check accepts is named by its ID, with why it does not apply above it (#241)", () => {
  const lines = read(".cargo/audit.toml").split("\n");
  const start = lines.indexOf("ignore = [");
  assert.notEqual(
    start,
    -1,
    ".cargo/audit.toml has no [advisories] ignore list",
  );
  assert.equal(lines[start - 1], "[advisories]");
  const end = lines.indexOf("]", start);
  assert.ok(end > start, "the ignore list is not closed on a line of its own");

  let reason = false;
  const accepted = [];
  for (const line of lines.slice(start + 1, end)) {
    if (/^ {2}# \S/.test(line)) {
      reason = true;
      continue;
    }
    const [, id] = /^ {2}"(RUSTSEC-\d{4}-\d{4})",$/.exec(line) ?? [];
    assert.ok(id, `not an advisory's ID or a reason: ${JSON.stringify(line)}`);
    assert.ok(reason, `${id} is accepted with no reason above it`);
    accepted.push(id);
    reason = false;
  }
  assert.equal(
    new Set(accepted).size,
    accepted.length,
    "an ID is listed twice",
  );
});

test("every pull request and every release checks pnpm-lock.yaml against npm's advisories with the pinned pnpm, and an advisory of any severity fails it (#252)", () => {
  const checks = parse(read(".github/workflows/checks.yml"));
  assert.ok("pull_request" in checks.on);
  assert.ok("workflow_call" in checks.on);
  assert.equal(release().jobs.checks.uses, "./.github/workflows/checks.yml");

  const job = checks.jobs["npm-advisories"];
  assert.ok(job, "no job checks npm's advisories");
  // On the tag the release calls the checks on, too.
  assert.equal(job.if, undefined);
  // With no version of its own, the action installs the pnpm that package.json pins.
  const setup = job.steps.findIndex(({ uses }) =>
    uses?.startsWith("pnpm/action-setup@"),
  );
  assert.notEqual(setup, -1, "the job installs no pnpm");
  assert.equal(job.steps[setup].with?.version, undefined);
  // On the command line, the level overrides one a configuration file might set.
  const audit = job.steps.findIndex(
    ({ run }) => run === "pnpm audit --audit-level low",
  );
  assert.ok(
    audit > setup,
    "the job does not audit with pnpm, failing on every severity",
  );
});

test("every npm advisory the check accepts is named by its GHSA ID, with why it does not apply above it (#252)", () => {
  const source = read("pnpm-workspace.yaml");
  const lines = source.split("\n");
  const lineAt = (offset) => source.slice(0, offset).split("\n").length - 1;
  const workspace = parseDocument(source);
  const config = workspace.get("auditConfig");
  assert.ok(isMap(config), "pnpm-workspace.yaml has no auditConfig");
  // Only by an advisory's own ID: not by a CVE, a severity or "unfixable".
  assert.deepEqual(
    config.items.map(({ key }) => key.value),
    ["ignoreGhsas"],
  );
  const ignored = config.get("ignoreGhsas");
  assert.ok(isSeq(ignored), "auditConfig.ignoreGhsas is not a list");

  const accepted = ignored.items.map((item) => {
    const id = item.value;
    assert.match(
      String(id),
      /^GHSA(-[2-9cfghjmpqrvwx]{4}){3}$/,
      `not a GitHub advisory's ID: ${JSON.stringify(id)}`,
    );
    // The line right above the ID is a comment: the last line of its reason.
    assert.match(
      lines[lineAt(item.range[0]) - 1] ?? "",
      /^\s*# \S/,
      `${id} is accepted with no reason above it`,
    );
    return id;
  });
  assert.equal(
    new Set(accepted).size,
    accepted.length,
    "an ID is listed twice",
  );
});

test("a release's checks build no dry run beside the release's own build", () => {
  const checks = parse(read(".github/workflows/checks.yml"));
  assert.equal(
    checks.jobs["release-build"].if,
    "${{ !startsWith(github.ref, 'refs/tags/') }}",
  );
});

// Spec #360, decision 56: the command line's client document is published and verified
// before a command line that depends on it is released (#377).
test("a release's checks hold the published client document strictly, a pull request's and main's do not, and nothing is published before they pass", () => {
  const checks = parse(read(".github/workflows/checks.yml"));
  const step = checks.jobs["lint-and-packages"].steps.find(
    ({ run }) => run === "pnpm test",
  );
  assert.deepEqual(Object.keys(step.env ?? {}), ["CLIENT_DOCUMENT_CHECK"]);
  // The name the test reads its mode from.
  assert.match(
    read("scripts/client-document.test.mjs"),
    /process\.env\.CLIENT_DOCUMENT_CHECK === "strict"/,
  );
  const mode = (github) => evaluate(step.env.CLIENT_DOCUMENT_CHECK, { github });
  // The release calls the checks on its tag, and a called workflow has its caller's ref.
  assert.equal(mode({ ref: "refs/tags/v0.2.0", event_name: "push" }), "strict");
  assert.equal(
    mode({ ref: "refs/pull/377/merge", event_name: "pull_request" }),
    "",
  );
  assert.equal(mode({ ref: "refs/heads/main", event_name: "push" }), "");

  const { jobs } = release();
  assert.equal(jobs.checks.uses, "./.github/workflows/checks.yml");
  // Each job that puts something where others take it from: the registries, the
  // release's page, the handbook's archive and the deployment.
  for (const publishing of [
    "github-release",
    "npm",
    "crates-io",
    "pypi",
    "handbook",
    "deploy",
  ]) {
    assert.ok(jobs[publishing], `no job ${publishing}`);
    assert.ok(
      before(jobs, publishing).has("checks"),
      `${publishing} does not wait for the checks`,
    );
  }
});

test("on every pull request and before a release, the native crate's tests of its files run on Windows, its tests of Windows among them", () => {
  const { jobs } = parse(read(".github/workflows/checks.yml"));
  const job = jobs["native-on-windows"];
  assert.ok(
    job,
    "no job of the checks runs the native crate's tests of its files on Windows",
  );
  assert.equal(job["runs-on"], "windows-latest");
  const runs = job.steps.flatMap(({ run }) => run ?? []);
  assert.ok(
    runs.includes("cargo test -p zae-tunnel-native --features files --locked"),
    runs.join("\n"),
  );
  // The release calls the checks on its tag, and publishes nothing before they pass
  // (release.yml).
  assert.equal(release().jobs.checks.uses, "./.github/workflows/checks.yml");
  assert.equal(
    job["continue-on-error"],
    undefined,
    "a failure must stop the release",
  );
  for (const step of job.steps) {
    assert.equal(step["continue-on-error"], undefined, JSON.stringify(step));
  }
  // A pull request, a push to main and a release's tag each start it.
  assert.equal(job.if, undefined);
});

test("the release builds the wheel from inside the repository, where rust-toolchain.toml names the toolchain", (t) => {
  // A copy of the script in a repository of stand-ins: a runner has no default
  // toolchain, and rustup takes the pinned one only below rust-toolchain.toml.
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-release-program-"));
  t.after(() => rmSync(folder, { recursive: true }));
  const repository = join(folder, "repository");
  const bin = join(folder, "bin");
  const out = join(folder, "out");
  const target = "x86_64-unknown-linux-gnu";
  for (const path of [
    "scripts/ci",
    `target/${target}/release`,
    "crates/zae-tunnel-python",
  ])
    mkdirSync(join(repository, path), { recursive: true });
  mkdirSync(bin);
  copyFileSync(
    join(root, "scripts/ci/release-program.sh"),
    join(repository, "scripts/ci/release-program.sh"),
  );
  writeFileSync(join(repository, "Cargo.toml"), 'version = "1.2.3"\n');
  writeFileSync(join(repository, "LICENSE"), "");
  writeFileSync(join(repository, "rust-toolchain.toml"), "");
  writeFileSync(join(repository, `target/${target}/release/zae-tunnel`), "");
  writeFileSync(
    join(repository, "scripts/python-venv.sh"),
    `python_venv() { venv_bin=${JSON.stringify(bin)}; }\n`,
  );
  // Each Rust tool says where it ran.
  for (const tool of ["cargo", "maturin"])
    writeFileSync(
      join(bin, tool),
      `#!/usr/bin/env bash\necho "${tool} $PWD" >>${JSON.stringify(join(folder, "ran"))}\n`,
      { mode: 0o755 },
    );
  const ran = spawnSync(
    "bash",
    [join(repository, "scripts/ci/release-program.sh"), target, out],
    {
      cwd: repository,
      env: { ...process.env, PATH: `${bin}:${process.env.PATH}` },
      encoding: "utf8",
    },
  );
  assert.equal(ran.status, 0, ran.stderr);
  assert.deepEqual(
    readFileSync(join(folder, "ran"), "utf8").trim().split("\n"),
    [`cargo ${repository}`, `maturin ${repository}`],
  );
  assert.ok(readdirSync(out).includes(`zae-tunnel-1.2.3-${target}.tar.gz`));
});
