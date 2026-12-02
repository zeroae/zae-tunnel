# prototype/noise-channel — THROWAWAY

Feasibility spike for issue #35: does the Noise channel, with a signed grant in its first message, run in the browser build of the core? Never merged. Answers in [RESULTS.md](RESULTS.md). No AWS, no Docker.

Run the demo (builds, then drives headless Chromium against a native agent on 127.0.0.1:19500; page served on 19501):

    ./demo.sh

Needs Rust with `wasm32-unknown-unknown`, Node, the Chromium in `~/.cache/ms-playwright` (linux-arm64 path in `run_demo.mjs`), and `wasm-bindgen` 0.2.130 at `.tools/bin/wasm-bindgen`:

    cargo install --root "$PWD/.tools" wasm-bindgen-cli --version 0.2.130 --locked

Other commands: `./sizes.sh` (wasm sizes; uses `.tools/bin/wasm-opt` if present), `target/release/zt-agent selftest 19500 100` (native client, same path), `target/release/zt-agent bench 100` (crypto only).

| Path | What |
|---|---|
| `crates/chan` | no-I/O channel: Noise IK + grant verification (`grant.rs`) |
| `crates/wasm` | wasm-bindgen shim: the existing core's `Tunnel` (from `../wasm-core`) plus the channel |
| `crates/agent` | native agent (WebSocket server), native client, bench |
| `web/demo.html`, `run_demo.mjs` | page and driver; the driver is also the broker stand-in (signs grants with a key made at run time) |
| `evidence/` | output of the runs quoted in RESULTS |
