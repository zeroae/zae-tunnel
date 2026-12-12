// Builds the broker's and the issuer's Lambdas for arm64 and puts them in the package
// ready to deploy.
// It is a zip because only a zip keeps `bootstrap` executable: pnpm packs a plain
// file without its mode, and Windows has none.
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { zipSync } from "fflate";

// TLS has parts in C, for which an arm64 Linux machine has a compiler already. clang
// compiles for any, and TLS needs no headers of the target's from it.
const native = process.platform === "linux" && process.arch === "arm64";
const env = {
  CC_aarch64_unknown_linux_musl: native ? "cc" : "clang",
  ...process.env,
};

const run = (...args) =>
  execFileSync("cargo", args, {
    cwd: import.meta.dirname,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "inherit"],
    env,
  });

const target = "aarch64-unknown-linux-musl";
const programs = { broker: "zae-tunnel-broker", issuer: "zae-tunnel-issuer" };
run(
  ...["build", "--release", "--locked", "--target", target],
  ...Object.values(programs).flatMap((name) => ["--package", name]),
);
const { target_directory } = JSON.parse(
  run("metadata", "--no-deps", "--locked", "--format-version", "1"),
);
const dist = join(import.meta.dirname, "dist");
mkdirSync(dist, { recursive: true });
for (const [zip, name] of Object.entries(programs)) {
  const program = readFileSync(join(target_directory, target, "release", name));
  writeFileSync(
    join(dist, `${zip}.zip`),
    // A fixed time, so that the same program is the same asset.
    zipSync(
      { bootstrap: [program, { os: 3, attrs: 0o755 << 16 }] },
      { level: 9, mtime: new Date(1980, 0, 1) },
    ),
  );
}
