# Results: prototype/hybrid-key-exchange (issue #298)

## Answer

**It works, natively and in the browser.** `snow` 0.10.3 with 494 added and 8 removed lines completes `Noise_hybridIK_25519+MLKEM768_ChaChaPoly_SHA256` with `clatter` 2.3.0 in both directions, and runs as the client in headless Chromium against a native agent. Both tests the issue asks for pass: the handshake with `clatter`, and the check that knowing every ML-KEM secret does not open a session. The client's WebAssembly grows by 43,393 bytes (15,152 gzipped), or 29,000 (13,438 gzipped) after `wasm-opt -Os`.

One thing differs from the plan: `clatter`'s default ML-KEM (RustCrypto `ml-kem` 0.2) does not compile in one dependency graph with `ml-kem` 0.3, which the extended `snow` uses. The native tests therefore use `clatter`'s PQClean ML-KEM. `clatter` with `ml-kem` 0.2 is checked against our agent in the browser run alone, as initiator only.

## Sizes (`evidence/sizes.txt`)

The client's WebAssembly after `wasm-bindgen`, `opt-level="s"` with LTO, `gzip -9`, `wasm-opt` 0.133.0.

| build | raw | gzip | `-Os` raw | `-Os` gzip |
|---|---|---|---|---|
| (a) today: unmodified `snow` 0.10.3, the core's features | 117,757 | 42,362 | 91,394 | 37,829 |
| extended `snow`, hybrid feature off | 117,459 | 42,412 | 90,983 | 37,833 |
| (b) extended `snow`, both protocols | 161,150 | 57,514 | 120,394 | 51,267 |
| (c) `clatter` alone, hybrid only | 120,642 | 42,137 | 83,057 | 37,564 |
| (d) unmodified `snow` and `clatter` beside it, both protocols | 213,638 | 71,010 | 152,888 | 63,170 |

| difference | raw | gzip | `-Os` raw | `-Os` gzip |
|---|---|---|---|---|
| (b) − (a): what extending `snow` adds | +43,393 | +15,152 | +29,000 | +13,438 |
| (c) − (a): `clatter` instead of today's client | +2,885 | −225 | −8,337 | −265 |
| (d) − (a): what `clatter` adds beside `snow` | +95,881 | +28,648 | +61,494 | +25,341 |
| (d) − (b) | +52,488 | +13,496 | +32,494 | +11,903 |

- (c) speaks the new protocol alone, so it is not a client the project could ship while today's protocol stays. (d) was not in the issue; it is the same two protocols as (b) without changing `snow`.
- The builds are small clients (`crates/wasm`), not the core, which also holds `snow`, `sha2` and the rest. The core's own growth was not measured.
- (b) uses `ml-kem` 0.3.7; (c) and (d) use `ml-kem` 0.2.3. How much of (b) − (a) is `ml-kem` and how much the handshake was not separated.

## Handshake messages (`evidence/tests.txt`, `evidence/browser.txt`)

With a 600-byte payload in the first message and an empty one in the second:

| protocol | message 1 | message 2 | fits 16 KiB and 65,535 |
|---|---|---|---|
| `Noise_IK_25519_ChaChaPoly_SHA256` | 696 | 48 | yes |
| `Noise_hybridIK_25519+MLKEM768_ChaChaPoly_SHA256` | 4,168 | 3,424 | yes |

Message 1 is 3,568 bytes plus the payload (today 96 plus the payload), so a 16 KiB buffer takes a payload of up to 12,816 bytes. No round trip is added: two messages, the client's first with its keys and the payload.

## The handshake as built

Protocol name, which is `clatter`'s own string: `Noise_hybridIK_25519+MLKEM768_ChaChaPoly_SHA256` (the DH is `25519`, not `X25519`). Pre-message: the responder's X25519 key, then its ML-KEM key, each mixed into the hash after the empty prologue.

| message | tokens, in order, with their bytes |
|---|---|
| 1 | `skem` (1088, ciphertext in the clear as no key yet; `MixKeyAndHash`), `e` (32 X25519 + 1184 ML-KEM, in the clear), `es`, `s` (32+16 then 1184+16), `ss`, payload (+16) |
| 2 | `ekem` (1088, **in the clear**, `MixHash` and `MixKey`), `skem` (1088+16, `MixKeyAndHash`), `e` (32 + 1184), `ee`, `se`, payload (+16) |

Three things read from `clatter`'s source that a spec would have to say:

- **Message 2 carries an ephemeral ML-KEM public key that nothing encapsulates to.** `clatter`'s `e` always sends both halves, so 1,184 bytes of message 2, one ML-KEM key generation and 64 random bytes at the agent serve no later step of this pattern.
- **`ekem`'s ciphertext is not encrypted,** although there is a key by then. `snow`'s own `ekem1` (`hfs`) encrypts it.
- **The prologue.** `clatter` mixes one only if given one; `snow` and the Noise specification always do. With `clatter` given an empty prologue the two agree; given none, the first message does not decrypt (test `clatter_without_an_empty_prologue_does_not_agree`).

No other difference was met.

## With `clatter` (`crates/interop/tests/interop.rs`, `evidence/tests.txt`)

6 tests pass:

- extended `snow` initiates, `clatter` responds; and the reverse. Each: the 600-byte payload is read, both of the initiator's static keys arrive, both ends have the same handshake hash, and each decrypts a transport message of the other.
- today's pattern completes through the extended `snow` (`todays_pattern_still_completes`); `snow`'s own tests and test vectors pass with the additions off and on (`evidence/snow_own_tests.txt`).
- an agent with the right X25519 key and a wrong ML-KEM key cannot read the first message (`Error::Decrypt`), in the tests and in the browser. So the client's first message, grant included, is for the holder of both halves.
- the prologue difference above, and the sizes and random draws.

**The `ml-kem` conflict (`evidence/ml_kem_conflict.txt`).** `ml-kem` 0.2.3 requires `kem =0.3.0-pre.0`; `ml-kem` 0.3 requires `kem ^0.3`. Cargo keeps one of those, so a lock with both falls back to `ml-kem` 0.2.1, which does not compile against `kem` 0.3.0 (18 errors). This holds for a dev-dependency too: decision 5's "`clatter` in the tests alone" cannot use `clatter`'s RustCrypto feature while the shipped crate is on `ml-kem` 0.3. Two ways round it exist: `clatter`'s PQClean feature in the tests (done here; `clatter` calls it deprecated; it needs a C compiler), or the extended `snow` on `ml-kem` 0.2.3 with its pre-release `kem` (not tried). With the PQClean feature, `Cargo.lock` still lists `ml-kem` 0.2.1, which nothing builds (`cargo tree` shows no use of it).

## No weaker than today when the KEM is known (`crates/interop/tests/no_weaker.rs`)

One session is run, recording its four X25519 results and three ML-KEM shared secrets. The test reads the transcript with a symmetric state of its own, written from the Noise specification and the token order above:

```
what the reader holds                                client key  grant answer transport
everything (control)                                      opens  opens  opens     opens
every KEM secret, no X25519 result                           no     no     no        no
every KEM secret, X25519 results but es                      no     no     no        no
every KEM secret, X25519 results but ss                   opens     no     no        no
every KEM secret, X25519 results but ee                   opens  opens     no        no
every KEM secret, X25519 results but se                   opens  opens     no        no
every X25519 result, no KEM secret                           no     no     no        no
```

- **It shows** that all four X25519 results of `Noise_IK` (`es`, `ss`, `ee`, `se`) are still mixed in, each no later than in today's pattern, and that each is needed from there on; and that the KEM secrets are needed too. The control row shows the test's reading is the handshake's.
- **It does not show** that the construction is secure. It is a check of the wiring, on one session: not a proof, not a model of an active attacker, and it assumes HKDF and ChaCha20-Poly1305 behave. It does not look at the ML-KEM implementation.
- **From the pattern, not from the test:** on reading message 1 the agent has authenticated the client by X25519 alone (`ss`). The client's ML-KEM key arrives there, but holding it is proven only by a transport message from the client, which needs the `skem` of message 2.

## Randomness

All of it comes from the resolver's `Random`; the extended `snow` calls neither `getrandom` nor `ml-kem`'s random functions (it uses `from_seed` and `encapsulate_deterministic`, behind `ml-kem`'s `hazmat` feature).

| draws in one handshake | initiator | responder |
|---|---|---|
| today | 32 | 32 |
| hybrid | 32 (`skem`), 32 (`e`), 64 (`e`'s ML-KEM) = 128 | 32 (`ekem`), 32 (`skem`), 32 (`e`), 64 = 160 |

The client's static keys, made for each session, are 96 more (32 X25519, 64 ML-KEM). A tunnel's private key is 96 bytes: any 32 are an X25519 key and any 64 an ML-KEM-768 seed.

The core's way of drawing once fits, with a change: the host can still be asked for all the bytes at once, but `Once` (`crates/zae-tunnel-core/src/tunnel/noise.rs`) hands out one draw of the exact length and then fails, so it has to become a buffer handed out in order, as `Budget` is in `crates/wasm/src/lib.rs`.

## The changes to `snow` (`evidence/snow_diff.txt`)

| file | added | removed |
|---|---|---|
| `Cargo.toml` | 12 | 0 |
| `src/handshakestate.rs` | 179 | 2 |
| `src/resolvers/default.rs` | 103 | 3 |
| `src/builder.rs` | 80 | 1 |
| `src/params/patterns.rs` | 65 | 0 |
| `src/types.rs` | 44 | 0 |
| `src/params/mod.rs` | 11 | 2 |
| total | 494 | 8 |

**Where `hfs` fit:** the `Kem` trait, `CryptoResolver::resolve_kem`, `KemChoice`, the `25519+…` parsing of the name, the `kem` and `kem_re` fields (used for the ephemeral key).

**Where it did not:**

- `e1` and `ekem1` are other tokens: `e1` is encrypted and sits after the DH, `ekem1` encrypts its ciphertext. Four new tokens (`KemE`, `KemS`, `Ekem`, `Skem`) leave the `hfs` ones as they were.
- no static KEM key: a second `Kem` object, `kem_s` and `kem_rs`, two builder methods, `get_remote_static_kem`.
- `Kem::encapsulate` takes no randomness, `Kem::generate` cannot fail, and there is no way to set a private key. Four methods with defaults were added (`priv_len`, `set`, `try_generate`, `encapsulate_with_rng`), so that an implementation written for `hfs` still compiles. For ML-KEM the old `encapsulate` returns an error and the old `generate` panics if the RNG fails, so `Noise_XXhfs_25519+MLKEM768_…` parses and then fails.
- `hybrid` is a prefix of the pattern's name, where `hfs` is a suffix.

**Offering it upstream as it is.** It was not offered or discussed. What stands in the way, as read:

- `KemChoice` and `HandshakeModifier` are public enums without `#[non_exhaustive]`; the new variants break an exhaustive match, and sit behind a feature.
- The name and the token order are `clatter`'s, not the Noise specification's or its HFS draft's.
- `hybridIK` alone is accepted; no other pattern, and no `psk` with it.
- `ml-kem`'s implementation of `Kem` does not honour `generate` and `encapsulate` as the trait means them.
- No `get_remote_static_kem` on `TransportState` or `StatelessTransportState`.
- No tests inside `snow` for the additions; those here need `clatter`.
- 5 clippy warnings that the unchanged source (with `hfs`) does not have: 3 shadowed names, 2 functions over 100 lines (`evidence/clippy.txt`). Not formatted with the nightly options of `snow`'s `rustfmt.toml`. Its `mise` tasks (lint, deny, no-std check) were not run.

## The keys where an X25519 JWK is today (`evidence/jwk_sizes.txt`)

The places are the report's `public_key`, the broker's record, the session request's `client_key`, the answer's `tunnel_key` and the grant's `cnf`. In the new protocol the tunnel's and the client's public keys are each 1,216 bytes: 32 X25519 and 1,184 ML-KEM-768.

**Is there a JOSE form for ML-KEM keys?** Read on 2026-12-09 from the documents themselves:

- **The key type is registered:** `AKP` (Algorithm Key Pair), [RFC 9964](https://www.rfc-editor.org/rfc/rfc9964.txt) (May 2026, written for ML-DSA, and says the type suits other algorithms). Public key in `pub`, `alg` required, and an RFC 7638 thumbprint is over `alg`, `kty`, `pub`.
- **No `alg` for ML-KEM is registered:** none in [IANA's JOSE algorithms](https://www.iana.org/assignments/jose/web-signature-encryption-algorithms.csv).
- **A working group draft has one for HPKE:** [`draft-ietf-jose-hpke-pq-pqt-02`](https://datatracker.ietf.org/doc/draft-ietf-jose-hpke-pq-pqt/) (2026-12-04) puts ML-KEM-768 keys in `AKP` under `HPKE-12` and `HPKE-12-KE`. Those names mean an HPKE suite (SHAKE256, AES-256-GCM), not a key for a Noise handshake. Its `HPKE-9` is a combined `MLKEM768-X25519` key; whether that key's form fits `clatter`'s two separate keys was not read.
- [`draft-ietf-jose-pqc-kem-06`](https://datatracker.ietf.org/doc/draft-ietf-jose-pqc-kem/) covers COSE only and has been replaced by a COSE draft.

So a standard `kty` and member exist (`{"kty":"AKP","alg":…,"pub":…}`), and the `alg` value for this use would be our own or borrowed.

| as compact JSON | bytes |
|---|---|
| X25519 JWK today | 78 |
| ML-KEM-768 `AKP` JWK (`alg` is a placeholder, `ML-KEM-768`) | 1,620 |
| both | 1,698 |
| SHA-256 thumbprint of the ML-KEM JWK, base64url | 43 characters |

Both keys fit the limits read: a request body of 4,096 bytes, a report of 32 KiB.

**In the grant.** [RFC 7800](https://www.rfc-editor.org/rfc/rfc7800.txt), section 3.1: `cnf` "MUST represent only a single proof-of-possession key", and further keys go in other claims. So the table puts the ML-KEM half in a claim beside `cnf` (`cnf_kem`, a made-up name). `jkt` is the registered thumbprint member of `cnf` ([RFC 9449](https://www.rfc-editor.org/rfc/rfc9449), by IANA's registry).

| grant (JWT, ES256; made-up claim values) | JWT | message 1 |
|---|---|---|
| today | 518 | 614 |
| hybrid protocol name, X25519 alone | 538 | 4,106 |
| ML-KEM JWK in full | 2,723 | 6,291 |
| ML-KEM by thumbprint | 623 | 4,191 |

The handshake delivers the client's full ML-KEM key to the agent (the encrypted `s` of message 1), so an agent can compare a thumbprint with it; it does not need the key from the grant. The agent has to compare both halves: `get_remote_static` gives the X25519 one, `get_remote_static_kem` the other.

## Awkward for the core

- `Once` takes one draw (above).
- `SecretKey([u8; 32])`, `Ephemeral([u8; 32])`, `PublicKey([u8; 32])`, and `KEYS` and `OVERHEAD` in `noise.rs`, which size the buffer of a handshake message from 32-byte keys, are all too small.
- An ML-KEM public key from a seed costs a key generation, and `Builder` takes the seed alone: a client that needs its public key for the session request generates it twice, and an agent generates the tunnel's again for every first message it reads.
- `HandshakeState` holds two 4,096-byte arrays for the peer's KEM keys, and copies them into a checkpoint on the stack at each message. The core already boxes the state.
- The core's `Resolver` has to answer `resolve_kem`.
- Nothing about the shape with no I/O was awkward: still one message each way, written to and read from a buffer.

## Not done, not checked

- The extended `snow` inside the real core, and the core's size.
- Speed: handshake and key generation times were not measured (the `handshakeMs` in the browser's output is one run each, the first with warm-up).
- Constant-time behaviour of `ml-kem` or of the additions, zeroizing of the new secrets and buffers (the seed and shared-secret buffers on the stack are not cleared), and any security review.
- `clatter` with RustCrypto's ML-KEM as responder.
- Firefox, Safari, a real network, Windows, macOS.
- 32-bit targets other than `wasm32`; `snow`'s no-std check.
- The Trail of Bits review of `snow` was not read.
