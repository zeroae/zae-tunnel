# Results — prototype/noise-channel (issue #35)

## Verdict: works in the browser — yes

`Noise_IK_25519_ChaChaPoly_SHA256` through `snow` 0.10.3, with a signed grant (EdDSA JWT) in message 1, compiled to `wasm32-unknown-unknown`, ran in headless Chromium 159 (3 runs) as the client against a native agent over a local WebSocket. All five refusals fired and the good run moved 100 MB each way with matching SHA-256 at both ends. Not run in Firefox (see below). The one condition: the browser got randomness from a seed passed in by the host, not from `snow`'s default resolver (see "Randomness").

Everything below was observed unless marked *inferred*. Raw output is in `evidence/`.

## Sizes (after `wasm-bindgen`, `opt-level="s"`, LTO; gzip is `gzip -9`) — `evidence/sizes.txt`

| build | raw | gzip | with `wasm-opt -Os` raw | gzip |
|---|---|---|---|---|
| existing core (`prototype/wasm-core` shim) | 140,995 | 51,557 | 104,054 | 46,299 |
| ours, channel off (same core through our shim) | 141,257 | 51,617 | 104,311 | 46,359 |
| + Noise channel | 249,357 | 89,106 | 190,427 | 79,840 |
| + Noise channel + JWT verification | 277,050 | 98,667 | 212,915 | 88,857 |

So the channel adds about 108 KB raw (37 KB gzipped), the grant check another 28 KB (10 KB gzipped): about 136 KB raw, 47 KB gzipped together; with `wasm-opt -Os` about 109 KB raw, 42 KB gzipped. Caveats: our build links `sha2` 0.10 (the core) and 0.11 (snow, ours) side by side, so a real build that unifies them would be slightly smaller; the JWT check pulls `serde_json` and `ed25519-dalek` 3.0.0. `wasm-opt` is version 133, installed with `cargo install --root .tools wasm-opt` (built in about 7 minutes).

## Speed

Browser = headless Chromium, page as client, native agent, local WebSocket, 100 MB each way, 64 KiB app records batched 16 per WebSocket message (about 1 MB), release builds. Three runs (`evidence/browser_run{0,1,2}.txt`):

| | browser | native client (`selftest`, same WebSocket path) |
|---|---|---|
| upload (client to agent) | 82.3, 83.1, 85.6 MB/s | 292–313 MB/s |
| download (agent to client) | 80.2, 80.1, 81.0 MB/s | 404–422 MB/s |
| crypto only, no socket, encrypt / decrypt | 470–473 / 472–476 MB/s (both ends inside wasm) | 492–526 / 625–631 MB/s |
| handshake, page: WebSocket open to message 2 processed | 12.6, 7.9, 7.6 ms (module share 1.0–2.3 ms) | 2.1 and 11.6 ms (connect plus two messages; first number from the first run) |
| echo round trip, 64 B, n=1000 | median 0.1–0.2 ms, p95 0.4–0.5 ms | median 0.024–0.032 ms |

The browser's 80 MB/s over the socket is well below its 470 MB/s crypto-only figure, so the cipher is not the limit there. The rest is page-side work per byte (copying into the record buffer, hashing in wasm, a second copy through the wasm boundary, Chromium's WebSocket): *inferred*, I did not profile it. The ADR's 519 MB/s browser figure for ChaCha alone fits our 470 MB/s with framing and Poly1305 included. Other agents were measuring on the machine, so absolute numbers are noisy.

## First message

468 bytes framed (2-byte length, then 32 ephemeral + 48 encrypted static + payload + 16 tag), carrying a 370-byte grant. That is under Noise's 65,535-byte message limit by a wide margin; the grant could be about 65 KB before it mattered. (The unknown-protocol case is 461 bytes with a 363-byte grant.)

## How randomness and time reach the module

- **Randomness: bytes passed in by the host.** `snow` is built with `default-features = false, features = ["default-resolver", "use-curve25519", "use-chacha20poly1305", "use-sha2"]`, which leaves out `use-getrandom`, so nothing in the module asks the OS for randomness and there is no `getrandom` in the wasm at all. A small `CryptoResolver` wraps `DefaultResolver` for DH, hash and cipher and supplies its own `Random`: ChaCha20 (`rand_chacha` 0.9) keyed with a 32-byte seed the host hands in per channel and per key pair. The page makes seeds with `crypto.getRandomValues`; the native agent reads `/dev/urandom`. Chosen because it matches the core's rule (bytes in, bytes out; the host passes the seed, as `wasm-core` already does) and keeps tests deterministic. The alternative, `getrandom`'s `wasm_js` feature, would have worked too but ties the module to a browser import and a compile flag. Each seed must be fresh and secret; reusing one repeats the ephemeral key. *Not reviewed by anyone who knows crypto.*
- **Time:** only the agent needs it, to check `exp`: `grant::verify` takes `now_secs` as an argument (the native agent passes `SystemTime`; the page passes `Date.now()/1000` when it re-verifies its own grant). The client side of the channel needs no clock. The Noise handshake and transport have no time. The `native-1003` trap (host passing 0) cannot happen to a caller that reads the clock, but nothing stops a host from passing 0: `exp <= 0` is false, so *a host that passes 0 would accept expired grants* — the verify function should reject a zero `now`.

## Refusals (all by the native agent, which closes the WebSocket with code 4403 and a reason; the page saw each) — `evidence/browser_run0.txt`

The agent reads message 1, checks the grant, and only then sends message 2. So a refused client never receives a handshake reply or any ciphertext. (The brief said "completes the handshake, then verifies"; this is stricter. `get_remote_static` is available after message 1 in IK.)

| case | what the page did | agent log / close reason |
|---|---|---|
| wrong agent public key | used a random key as the agent's | `handshake failed (decrypt error)`: `snow` cannot decrypt message 1's static key |
| wrong client key | grant's `cnf` names another key, validly signed | `WrongKey` (cnf differs from Noise's `get_remote_static`) |
| tampered grant | payload claim changed after signing | `BadSignature` |
| expired grant | `exp` 400 s in the past | `Expired` |
| unknown protocol | grant says `noise-xx-448-aesgcm-blake2b`, validly signed | `UnknownProtocol` |
| good | | `ACCEPTED`, then traffic |

## The grant

Compact JWT, `alg` EdDSA (Ed25519; chosen over ES256 on the assumption that it avoids a second curve implementation in the wasm, *not measured against ES256*). Claims: `tun`, `own`, `exp`, `proto` (`noise-ik-25519-chachapoly-sha256`) and `cnf` = `{"jwk": {"kty":"OKP","crv":"X25519","x":<client static key>}}` per RFC 7800 (a JWK, not a thumbprint: simpler to compare and 80 bytes larger; a thumbprint would save space). The signature is checked first, then expiry, key binding, protocol; the header `alg` must be EdDSA. The broker key and agent key are made by the driver at run time and handed to the agent in environment variables; no key is on disk or in git.

## What `snow` makes awkward

- Its default RNG is the OS RNG behind the `use-getrandom` feature, which is on by default; with default features the wasm build needs `getrandom`'s JS support. Turning default features off and supplying a `CryptoResolver` works, but the resolver trait has to be re-implemented for all four primitives (we delegate three to `DefaultResolver`). `Random` is `Send + Sync` and boxed.
- It owns its buffers in the sense that every call wants a caller-supplied output slice of 65,535 bytes; the channel allocates one per call. The API is not zero-copy: each `encrypt` copies the plaintext into the frame, and our shim copies again across the wasm boundary. This is why we frame in our module and not in `snow`.
- `HandshakeState` has to be moved into transport mode with `into_transport_mode()`; holding it in an `Option` and `take()` is needed for a struct that owns both states.
- Nothing else got in the way: no threads, no `std` clock, no I/O.

## Crates (Cargo.lock has exact versions)

`snow` 0.10.3 (features above), `rand_chacha` 0.9, `ed25519-dalek` 3.0.0 (default features off), `sha2` 0.11, `serde`/`serde_json` 1, `wasm-bindgen` =0.2.130; native: `tungstenite` 0.24. Node: `playwright-core` ^1.65.2.

## Browsers

Chromium (the build in `~/.cache/ms-playwright/chromium-1255`, 159.0.8154.6): works. Firefox: **not run**; no Playwright Firefox is installed, and I did not download one.

## Not done

- Firefox/WebKit. A real SSM session underneath; this ran over a plain local WebSocket, so the session protocol's cutting of the 468-byte first message was not exercised.
- Partial reads in the *handshake* (each handshake message must arrive as exactly one WebSocket message; transport messages may be split anywhere, which `decrypt` handles, but I tested no split input).
- Rekeying, nonce exhaustion, closing handshakes, and error cases after the handshake.
- Profiling where the browser's 80 MB/s goes.
- No review of the seed-based RNG design; ADR 0003 already requires a security review before release.
