# prototype/hybrid-key-exchange: THROWAWAY

Issue #298: can `snow` be extended to a hybrid key exchange that `clatter` completes, in the browser build of the core? Never merged. The answer is in [RESULTS.md](RESULTS.md). No AWS.

Run it (tests, sizes, headless Chromium against a native agent on 127.0.0.1:19510, page on 19511):

    ./demo.sh

Needs the repository's Rust with `wasm32-unknown-unknown`, a C compiler (for `clatter`'s PQClean ML-KEM in the tests), Node with `npm`, and Playwright's Chromium in `~/.cache/ms-playwright/chromium-1255` (or `CHROMIUM=<path>`). The first run installs `wasm-bindgen` 0.2.130 and `wasm-opt` into `.tools/`.

| Path | What |
|---|---|
| `crates/snow` | `snow` 0.10.3: first commit is the published source unchanged, the next our additions (features `hybrid`, `use-ml-kem-768`) |
| `crates/interop` | tests: against `clatter` (`tests/interop.rs`), the wiring check (`tests/no_weaker.rs`) |
| `crates/wasm` | the client for the browser, both protocols, randomness passed in |
| `crates/agent` | the native responder over a WebSocket |
| `sizes/` | the comparison builds: unmodified `snow`, `clatter` alone, both |
| `web/demo.html`, `run_demo.mjs` | the page and its driver |
| `jwk_sizes.py` | the sizes of the keys as JWKs and in a grant |
| `evidence/` | the output RESULTS quotes |
