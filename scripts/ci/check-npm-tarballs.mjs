#!/usr/bin/env node
// Checks each npm tarball as the public npm registry will get it, before anything is
// published (#257, decisions 7 and 8): it is public, it names no registry of GitHub's, in
// its manifest or in any file it holds, and it carries the version the root Cargo.toml
// declares, under the name the release publishes it by (.github/workflows/release.yml).
//
//   node scripts/ci/check-npm-tarballs.mjs <tarball>...
import { execFileSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join, relative } from "node:path";

const PUBLIC_REGISTRY = "https://registry.npmjs.org";
const GITHUB_REGISTRY = "npm.pkg.github.com";

const root = join(import.meta.dirname, "../..");
const declared = /^\[workspace\.package\][^[]*?^version = "([^"]+)"/ms.exec(
  readFileSync(join(root, "Cargo.toml"), "utf8"),
)?.[1];

const tarballs = process.argv.slice(2);
if (tarballs.length === 0 || !declared) {
  console.error(
    declared
      ? "usage: node scripts/ci/check-npm-tarballs.mjs <tarball>..."
      : "the root Cargo.toml declares no version",
  );
  process.exit(2);
}

/** Every file under a folder, as paths relative to it. */
const filesOf = (folder) =>
  readdirSync(folder, { recursive: true, withFileTypes: true })
    .filter((entry) => entry.isFile())
    .map((entry) => relative(folder, join(entry.parentPath, entry.name)));

let problems = 0;
const problem = (tarball, text) => {
  problems += 1;
  console.log(`::error::${tarball}: ${text}`);
};

for (const tarball of tarballs) {
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-npm-tarball-"));
  try {
    execFileSync("tar", ["-xzf", tarball, "-C", folder]);
    const manifest = JSON.parse(
      readFileSync(join(folder, "package/package.json"), "utf8"),
    );
    if (manifest.version !== declared)
      problem(
        tarball,
        `carries version ${manifest.version}, not the declared ${declared}`,
      );
    const named = `${manifest.name.replace(/^@/, "").replace("/", "-")}-${manifest.version}.tgz`;
    if (basename(tarball) !== named)
      problem(
        tarball,
        `holds ${manifest.name}, which the release publishes as ${named}`,
      );
    const { access, registry } = manifest.publishConfig ?? {};
    if (access !== "public")
      problem(tarball, `publishConfig.access is ${access}, not public`);
    if (
      registry !== undefined &&
      registry.replace(/\/$/, "") !== PUBLIC_REGISTRY
    )
      problem(
        tarball,
        `publishConfig.registry names ${registry}, not ${PUBLIC_REGISTRY}`,
      );
    for (const file of filesOf(join(folder, "package"))) {
      if (readFileSync(join(folder, "package", file)).includes(GITHUB_REGISTRY))
        problem(tarball, `${file} names ${GITHUB_REGISTRY}`);
    }
  } finally {
    rmSync(folder, { recursive: true });
  }
}
process.exit(problems === 0 ? 0 : 1);
