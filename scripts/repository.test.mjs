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

const root = join(import.meta.dirname, "..");
const run = (command, ...args) =>
  execFileSync(command, args, { cwd: root, encoding: "utf8" });
const read = (path) => readFileSync(join(root, path), "utf8");

const declaredVersion = /^version = "(.+)"$/m.exec(read("Cargo.toml"))[1];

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
  }
});

test("a package packed with another of ours asks for the declared version of it", (t) => {
  const fixture = mkdtempSync(join(tmpdir(), "zae-tunnel-fixture-"));
  t.after(() => rmSync(fixture, { recursive: true }));
  for (const path of [".pnpmfile.cjs", "Cargo.toml", "pnpm-workspace.yaml"]) {
    cpSync(join(root, path), join(fixture, path));
  }
  const add = (name, manifest) => {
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
  add("lower", {});
  add("upper", { dependencies: { "@zeroae/lower": "workspace:^" } });

  const pnpm = (...args) =>
    execFileSync("pnpm", args, { cwd: fixture, encoding: "utf8" });
  pnpm("install", "--offline");
  pnpm("--filter", "@zeroae/upper", "pack", "--pack-destination", fixture);

  const tarball = join(fixture, `zeroae-upper-${declaredVersion}.tgz`);
  const manifest = JSON.parse(
    run("tar", "-xOf", tarball, "package/package.json"),
  );
  assert.deepEqual(manifest.dependencies, {
    "@zeroae/lower": `^${declaredVersion}`,
  });
});

test("no check on a pull request can hold a credential", () => {
  const workflows = readdirSync(join(root, ".github/workflows"))
    .map((name) => [name, read(`.github/workflows/${name}`)])
    .filter(([, text]) => /\bpull_request/.test(text));
  assert.notEqual(workflows.length, 0);
  for (const [name, text] of workflows) {
    assert.match(text, /^permissions:\n {2}contents: read\n(?! )/m, name);
    assert.doesNotMatch(
      text,
      /id-token|write-all|\bsecrets\b|pull_request_target|configure-aws-credentials|environment:/,
      name,
    );
  }
});
