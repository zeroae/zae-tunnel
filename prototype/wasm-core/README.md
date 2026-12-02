# prototype/wasm-core — THROWAWAY

Feasibility spike for issue #10 (can a Rust core compiled to WebAssembly carry a WebSocket from a browser page to the box?). Never merged. Answers in [RESULTS.md](RESULTS.md).

Run the demo (one session, about $0.05):

    ./demo.sh

Needs the sandbox box running (`prototype/sandbox`), `aws` signed in as `zeroae-code/ZAEPowerUserAccess`, Docker, Node, Rust with `wasm32-unknown-unknown`, and wasm-bindgen 0.2.130 in `.tools/`:

    rustup target add wasm32-unknown-unknown
    cargo install --root "$PWD/.tools" wasm-bindgen-cli --version 0.2.130 --locked

The demo uses `playwright-core` with the `chromium-1255` build in `~/.cache/ms-playwright` (linux-arm64 path in `run_*.mjs`; edit it elsewhere). Credentials (client role, temporary) go to `.creds.json`, which is git-ignored and served only by the local dev server.

| Path | What |
|---|---|
| `crates/core` | sans-I/O protocol core (`proto.rs`, `smux.rs`) plus the demo app (`inner_ws.rs`, `demo.rs`) |
| `crates/wasm` | wasm-bindgen shim, 19 lines |
| `crates/native` | same core under a blocking `tungstenite` client (does not work yet, see RESULTS) |
| `web/` | demo page, step 2 page, SigV4 in WebCrypto |
| `probe_py.py` | step 1: whole `Port` session in Python with an unsigned WebSocket |
| `run_step2.mjs`, `run_demo.mjs` | headless Chromium drivers; `evidence/` has their output |
