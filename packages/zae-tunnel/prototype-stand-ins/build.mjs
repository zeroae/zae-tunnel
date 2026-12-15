// PROTOTYPE (#472). What the package's build would make: `shared-worker.js`, one file that
// holds everything but `core.wasm`, and `core.wasm` beside it. Run by the other scripts.
import { copyFileSync, mkdirSync, readFileSync, statSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { build } from "esbuild";

// The client opens Node's duplex stream from `./stream.js`, which a worker never does: a bundle
// that leaves the import in cannot be bundled again (Vite fails on it), so it is an empty module.
const noStream = {
  name: "no-stream",
  setup: (b) => {
    b.onResolve({ filter: /\/stream\.js$/ }, () => ({
      path: "stream",
      namespace: "empty",
    }));
    b.onLoad({ filter: /.*/, namespace: "empty" }, () => ({
      contents: "export const TunnelStream = undefined;",
    }));
  },
};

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
  external: ["node:*"],
  plugins: [noStream],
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
  external: ["node:*"],
  plugins: [noStream],
  logLevel: "warning",
});
copyFileSync(`${HERE}../dist/core.wasm`, `${HERE}build/core.wasm`);
const size = (f) => statSync(`${HERE}build/${f}`).size;
console.log(
  JSON.stringify({
    "shared-worker.js": size("shared-worker.js"),
    min: size("shared-worker.min.js"),
    gzipMin: gzipSync(readFileSync(`${HERE}build/shared-worker.min.js`)).length,
    "core.wasm": size("core.wasm"),
  }),
);
