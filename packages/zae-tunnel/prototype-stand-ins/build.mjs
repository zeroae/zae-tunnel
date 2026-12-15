// PROTOTYPE (#472). What the package's build would make: `shared-worker.js`, one file that
// holds everything but `core.wasm`, and `core.wasm` beside it. Run by the other scripts.
import { copyFileSync, mkdirSync, statSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { readFileSync } from "node:fs";
import { build } from "esbuild";

const HERE = new URL("./", import.meta.url).pathname;
mkdirSync(`${HERE}build`, { recursive: true });
await build({
  absWorkingDir: HERE,
  entryPoints: ["worker.js"],
  outfile: "build/shared-worker.js",
  bundle: true,
  format: "esm",
  platform: "browser",
  target: "es2023",
  external: ["node:*", "*/stream.js"],
  logLevel: "warning",
});
await build({
  absWorkingDir: HERE,
  entryPoints: ["worker.js"],
  outfile: "build/shared-worker.min.js",
  bundle: true,
  minify: true,
  format: "esm",
  platform: "browser",
  target: "es2023",
  external: ["node:*", "*/stream.js"],
  logLevel: "warning",
});
copyFileSync(`${HERE}../dist/core.wasm`, `${HERE}build/core.wasm`);
const size = (f) => statSync(`${HERE}build/${f}`).size;
console.log(JSON.stringify({ "shared-worker.js": size("shared-worker.js"), min: size("shared-worker.min.js"), gzipMin: gzipSync(readFileSync(`${HERE}build/shared-worker.min.js`)).length, "core.wasm": size("core.wasm") }));
