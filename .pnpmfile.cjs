// Gives every npm package the version Cargo.toml declares, when it is packed or
// published. On disk each package.json holds the placeholder 0.0.0.
const { readFileSync } = require("node:fs");
const { join } = require("node:path");

const [, version] = /^version = "(.+)"$/m.exec(
  readFileSync(join(__dirname, "Cargo.toml"), "utf8"),
);

function beforePacking(manifest) {
  manifest.version = version;
  // pnpm has already resolved `workspace:` ranges to the placeholder by now
  // (measured with pnpm 12.25.1 on 2026-12-02).
  for (const field of [
    "dependencies",
    "peerDependencies",
    "optionalDependencies",
  ]) {
    for (const [name, range] of Object.entries(manifest[field] ?? {})) {
      if (/^[~^]?0\.0\.0$/.test(range)) {
        manifest[field][name] = range.replace("0.0.0", version);
      }
    }
  }
  return manifest;
}

module.exports = { hooks: { beforePacking } };
