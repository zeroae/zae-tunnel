// Builds the core as WebAssembly (crates/zae-tunnel-wasm) and puts it in the package,
// where the driver loads it from beside itself.
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import { join } from "node:path";

const run = (...args) =>
  execFileSync("cargo", args, {
    cwd: import.meta.dirname,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "inherit"],
  });

const target = "wasm32-unknown-unknown";
run(
  ...["build", "--release", "--locked"],
  ...["--package", "zae-tunnel-wasm", "--target", target],
);
const { target_directory } = JSON.parse(
  run("metadata", "--no-deps", "--locked", "--format-version", "1"),
);
const dist = join(import.meta.dirname, "dist");
mkdirSync(dist, { recursive: true });
copyFileSync(
  join(target_directory, target, "release", "zae_tunnel_wasm.wasm"),
  join(dist, "core.wasm"),
);
