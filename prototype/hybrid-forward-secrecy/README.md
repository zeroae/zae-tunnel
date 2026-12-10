# prototype/hybrid-forward-secrecy: THROWAWAY

Issue #306: does `Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256`, Noise's own Hybrid Forward Secrecy
with ML-KEM-768, run through `snow` in the browser build, and at what cost? Never merged. The answer
is in [RESULTS.md](RESULTS.md). No AWS.

Run it (tests, `snow`'s tests, sizes, headless Chromium against a native agent on 127.0.0.1:19520
with the page on 19521, then the checks against other implementations):

    ./demo.sh

Needs the repository's Rust with `wasm32-unknown-unknown`, a C compiler (for `snow`'s own Kyber1024
tests), Node with `npm`, Playwright's Chromium in `~/.cache/ms-playwright/chromium-1255` (or
`CHROMIUM=<path>`), the first prototype's folder beside this one (for today's size), and network
access. The first run installs `wasm-bindgen` 0.2.130 and `wasm-opt` into `.tools/`, and fetches
Go 1.27.5 and two repositories into `target/interop/` (the Go download is pinned for arm64 Linux;
elsewhere set `GO=`).

| Path | What |
|---|---|
| `crates/snow` | `snow` 0.10.3: first commit is the published source unchanged, the next the 4 lines added |
| `crates/hfs` | the resolver and the ML-KEM-768 `Kem`, outside `snow`; the tests: both protocols, what each reader opens, the two outside checks |
| `crates/unmodified` | the same source over `snow` 0.10.3 from crates.io |
| `crates/wasm` | the client for the browser, both protocols, randomness passed in |
| `crates/agent` | the native responder over a WebSocket |
| `sizes/unmodified` | the client over unmodified `snow`, for its size |
| `interop.sh`, `interop/go` | the Go peer on a fork of `flynn/noise`, and libp2p's test vectors |
| `web/demo.html`, `run_demo.mjs` | the page and its driver |
| `evidence/` | the output RESULTS quotes |
