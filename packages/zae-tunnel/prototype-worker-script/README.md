# PROTOTYPE: can a package make its own SharedWorker?

Throwaway, for [How does a page turn on the shared session, and what does its app serve for it?](https://github.com/zeroae/zae-tunnel/issues/451). `fake-tunnel/` is a package of the same shape as ours: a module, `core.wasm` beside it, and `shared-worker.js` beside it, which the package itself starts with `new SharedWorker(new URL("./shared-worker.js", import.meta.url), { type: "module" })`. Run on 15 December 2026 in Chromium 159.0.8154.6.

Loaded in the page and in the SharedWorker, with `core.wasm` fetched in both:

| The app uses                                                                            | The page                | The SharedWorker |
| --------------------------------------------------------------------------------------- | ----------------------- | ---------------- |
| No bundler, an import map                                                               | Loads                   | Loads            |
| Vite 8.4.4, build                                                                       | Loads                   | Loads            |
| Vite, dev server, with the package optimised and excluded from that                     | Loads                   | Loads            |
| webpack 5.113.0                                                                         | Loads                   | Loads            |
| esbuild 0.28.2                                                                          | **`core.wasm` missing** | **File missing** |
| Rollup 4.71.1                                                                           | **`core.wasm` missing** | **File missing** |
| esbuild, with `core.wasm` and the worker, bundled as one file, copied beside its output | Loads                   | Loads            |

Parcel 2.16.4 failed to build the page, and nobody looked into why.

Two tabs and one worker URL:

| What differs                                      | The second tab gets                                   |
| ------------------------------------------------- | ----------------------------------------------------- |
| The server has a new release of the script        | **The old release's code**, from the worker that runs |
| The same, with the release in the worker's `name` | The new release's, in a worker of its own             |
| Only one of the tabs asks for `extendedLifetime`  | An `error` event with no message                      |

What fails, and how:

| Why                                          | How                                       |
| -------------------------------------------- | ----------------------------------------- |
| The script is of another origin              | `new SharedWorker` throws `SecurityError` |
| The script is not there                      | An `error` event with no message          |
| `Content-Security-Policy: worker-src 'none'` | An `error` event with no message          |

`script-src 'self'` lets the worker load.

```sh
cd app && npm install --install-links
npx vite build --outDir out-vite
npx webpack
npx esbuild main.js --bundle --format=esm --splitting --outdir=out-esbuild && cp index.html out-esbuild/
npx rollup main.js -d out-rollup -f es -p @rollup/plugin-node-resolve && cp index.html out-rollup/ && cp index.html out-webpack/
node ../check.mjs
mkdir copied && cp out-esbuild/* ../fake-tunnel/dist/core.wasm copied/
npx esbuild ../fake-tunnel/dist/shared-worker.js --bundle --format=esm --outfile=copied/shared-worker.js
node ../check2.mjs
```

Not run: our own package in a SharedWorker through a bundler.
