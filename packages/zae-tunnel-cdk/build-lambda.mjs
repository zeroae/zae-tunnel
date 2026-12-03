// Builds the broker's Lambda for arm64 and puts it in the package ready to deploy.
// It is a zip because only a zip keeps `bootstrap` executable: pnpm packs a plain
// file without its mode, and Windows has none.
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { zipSync } from "fflate";

const run = (...args) =>
  execFileSync("cargo", args, {
    cwd: import.meta.dirname,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "inherit"],
  });

const target = "aarch64-unknown-linux-musl";
run(
  ...["build", "--release", "--locked"],
  ...["--package", "zae-tunnel-broker", "--target", target],
);
const { target_directory } = JSON.parse(
  run("metadata", "--no-deps", "--locked", "--format-version", "1"),
);
const program = readFileSync(
  join(target_directory, target, "release", "zae-tunnel-broker"),
);

const dist = join(import.meta.dirname, "dist");
mkdirSync(dist, { recursive: true });
writeFileSync(
  join(dist, "broker.zip"),
  // A fixed time, so that the same program is the same asset.
  zipSync(
    { bootstrap: [program, { os: 3, attrs: 0o755 << 16 }] },
    { level: 9, mtime: new Date(1980, 0, 1) },
  ),
);
