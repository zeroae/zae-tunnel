# Results: prototype/hybrid-forward-secrecy (issue #306)

## Answer

**It works, natively and in the browser.** `snow` 0.10.3 with 4 added lines (both for parsing the name `MLKEM768`) completes `Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256`, the KEM supplied by a resolver of our own outside `snow`; without those lines, `snow` as published gives the same bytes through `NoiseParams::new`, with `Kyber1024` standing in for the KEM in the parameters. The client's WebAssembly grows by 35,457 bytes (12,453 gzipped), or 23,539 (11,352 gzipped) after `wasm-opt -Os`, and the two messages grow from 696 and 48 bytes to 1,896 and 1,152, with no added round trip.

**One thing found while reading bears on it:** on 2026-12-09 `snow`'s owner opened a draft pull request, [#226](https://github.com/mcginty/snow/pull/226), that removes the `hfs` extension altogether. It was open and unmerged when read (2026-12-10).

## Sizes (`evidence/sizes.txt`)

The client's WebAssembly after `wasm-bindgen`, `opt-level="s"` with LTO, `gzip -9`, `wasm-opt` 0.133.0: the first prototype's settings.

| build | raw | gzip | `-Os` raw | `-Os` gzip |
|---|---|---|---|---|
| (a) today: unmodified `snow` 0.10.3 | 117,757 | 42,362 | 91,394 | 37,829 |
| **(b) HFS: `snow` + 4 lines, both protocols** | **153,214** | **54,815** | **114,933** | **49,181** |
| (b2) HFS: `snow` unmodified, both protocols | 154,835 | 55,148 | 115,829 | 49,440 |
| first prototype: extended `snow`, `hybrid` off | 117,459 | 42,412 | 90,983 | 37,833 |
| first prototype: extended `snow`, `hybridIK` and today | 161,150 | 57,514 | 120,394 | 51,267 |
| first prototype: `clatter` alone, `hybridIK` only | 120,642 | 42,137 | 83,057 | 37,564 |
| first prototype: `snow` and `clatter` beside it | 213,638 | 71,010 | 152,888 | 63,170 |

| difference from (a) | raw | gzip | `-Os` raw | `-Os` gzip |
|---|---|---|---|---|
| (b) HFS | +35,457 | +12,453 | +23,539 | +11,352 |
| (b2) HFS over unmodified `snow` | +37,078 | +12,786 | +24,435 | +11,611 |
| first prototype's (b), for comparison | +43,393 | +15,152 | +29,000 | +13,438 |

- (a) reproduces the first prototype's 117,757 exactly: it is built from that prototype's own source and lock file.
- (b) and (b2) are this prototype's client (`crates/wasm`), whose source differs from (a)'s (no static KEM key; the resolver is `crates/hfs`). So a difference includes the source's.
- These are small clients, not the core. The core's growth was not measured. Which part of (b) − (a) is `ml-kem` was not separated.

## Handshake messages (`evidence/tests.txt`, `evidence/browser.txt`)

600-byte payload in the first message (the grant's stand-in), empty payload in the second.

**`Noise_IK_25519_ChaChaPoly_SHA256` (today)**

| message | token or part | bytes | encrypted |
|---|---|---|---|
| 1 | `e` | 32 | no |
| | `es` | 0 | |
| | `s` | 48 (32 + 16) | yes, under `es` |
| | `ss` | 0 | |
| | payload | 616 | yes, under `es`, `ss` |
| | **total** | **696** | |
| 2 | `e` | 32 | no |
| | `ee`, `se` | 0 | |
| | payload | 16 (tag alone) | yes |
| | **total** | **48** | |

**`Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256`**

| message | token or part | bytes | encrypted |
|---|---|---|---|
| 1 | `e` | 32 | no |
| | `es` | 0 | |
| | `e1` (ML-KEM-768 public key) | 1,200 (1,184 + 16) | yes, under `es` |
| | `s` | 48 (32 + 16) | yes, under `es` |
| | `ss` | 0 | |
| | payload | 616 | yes, under `es`, `ss` |
| | **total** | **1,896** | |
| 2 | `e` | 32 | no |
| | `ee` | 0 | |
| | `ekem1` (ciphertext; then `MixKey` of the KEM secret) | 1,104 (1,088 + 16) | yes, under `ee` |
| | `se` | 0 | |
| | payload | 16 (tag alone) | yes, under all of the above |
| | **total** | **1,152** | |

Beside the payload, message 1 takes 1,296 bytes (today 96) and message 2 1,152 (today 48). The first prototype's `hybridIK` messages were 4,168 and 3,424.

**Random bytes drawn in a handshake** (all from the host, through one source):

| | initiator | responder |
|---|---|---|
| today | 32 (`e`) | 32 (`e`) |
| HFS | 32 (`e`) + 64 (`e1`'s ML-KEM seed) = 96 | 32 (`e`) + 32 (`ekem1`) = 64 |
| first prototype's `hybridIK` | 128 | 160 |

The client's static key for the session is 32 more, as today. No key is new: the tunnel's and the client's static keys are 32-byte X25519 keys.

## What each reader opens (`crates/hfs/tests/readers.rs`)

One session of each protocol is run, recording the four X25519 results (`es`, `ss`, `ee`, `se`) and the ML-KEM shared secret. The test reads the transcript with a symmetric state of its own, written from the Noise specification and `snow`'s token order. "Payload 1" is where the grant is; "payload 2" is the answer; "transport" is the first message after the handshake.

**`IKhfs`**

| what the reader holds | client key | payload 1 | payload 2 | transport |
|---|---|---|---|---|
| everything (control) | opens | opens | opens | opens |
| every ML-KEM secret, no X25519 result | no | no | no | no |
| every ML-KEM secret, X25519 results but `es` | no | no | no | no |
| every ML-KEM secret, X25519 results but `ss` | opens | no | no | no |
| every ML-KEM secret, X25519 results but `ee` | opens | opens | no | no |
| every ML-KEM secret, X25519 results but `se` | opens | opens | no | no |
| **every X25519 result, no ML-KEM secret** | **opens** | **opens** | **no** | **no** |

**Today's `IK`**, read the same way: the first six rows are identical, and in the last the reader opens all four.

- **So the recorder who later breaks X25519** opens the client's static key and the first message's payload (the grant), and does not open the second message's payload or the transport. By the order of the tokens, they also open `e1`, the ML-KEM public key, which the table does not list.
- **A reader with every ML-KEM secret is no better off than against today's protocol:** the test asserts the first six rows equal.
- **It shows** the wiring on one session. **It does not show** that the construction is secure: not a proof, no active attacker, and HKDF, ChaCha20-Poly1305 and the ML-KEM implementation are assumed to behave.

## In the browser and natively

`evidence/browser.txt`: headless Chromium 159 as the client, a native agent, a local WebSocket. Today's protocol and HFS each carried 10,000,000 bytes each way with matching SHA-256. An HFS client with the wrong key for the tunnel was refused by the agent (`decrypt error`). `evidence/randomness.txt`: the client's dependency tree has no `getrandom` (the native agent's has one, through `tungstenite`).

## The changes to `snow` (`evidence/snow_diff.txt`)

`git diff --stat` from the unchanged-snow commit:

```
 .../crates/snow/src/params/mod.rs        | 3 +++
 .../crates/snow/src/resolvers/default.rs | 1 +
 2 files changed, 4 insertions(+)
```

- `params/mod.rs`: the variant `KemChoice::MlKem768` and its doc comment, and `"MLKEM768"` in `from_str`.
- `resolvers/default.rs`: one match arm, `MlKem768 => None`, needed because the match is exhaustive and compiled with `use-pqcrypto-kyber1024`. With the default resolver alone the name therefore parses and the build of a handshake fails (from reading; not run).
- No token, no placement, no buffer constant, no trait and no `Cargo.toml` is changed. `ml-kem` is not a dependency of `snow` here.

**What the resolver outside `snow` supplies** (`crates/hfs/src/lib.rs`, 167 lines with comments): the `Kem` for ML-KEM-768, and its randomness.

- `Kem::encapsulate` takes no randomness, so our `Kem` holds a second handle to the resolver's source (`Arc<Mutex<…>>`, since `Kem` is `Send + Sync` and `encapsulate` takes `&self`). The first prototype changed the trait instead; that is not needed.
- Key generation gets the resolver's `Random` from `snow` and uses `ml-kem`'s `from_seed`; encapsulation draws 32 bytes and uses `encapsulate_deterministic` (behind `ml-kem`'s `hazmat` feature). `ml-kem` is built without its `getrandom` feature.
- `Kem::generate` returns nothing, so too few random bytes there is a panic. In `encapsulate` they reach the caller as `Error::Kem`, not `Error::Rng` (both have tests).

**Even the name's parsing can be done outside:** `NoiseParams::new` is public, takes the name (which is what gets hashed) and a `KemChoice` apart from it. `crates/unmodified` passes the real name and `Kyber1024`, which only our resolver reads. The test `unmodified_snow_gives_the_same_bytes` runs both with the same keys and random bytes: the two handshake messages, the handshake hash and a transport message each way are equal.

`snow`'s own tests pass (`evidence/snow_own_tests.txt`): as published, with `hfs`, with `hfs` and `use-pqcrypto-kyber1024`, and with `vector-tests` added. With `hfs` alone none of them exercises HFS: its three HFS tests need Kyber1024. `cargo clippy --features hfs,use-pqcrypto-kyber1024` on the patched copy gave no warning in `snow`.

## The HFS specification

[noise_hfs_spec](https://github.com/noiseprotocol/noise_hfs_spec), the text of `noise_hfs.md`, read 2026-12-10.

- **Status and date:** "KEM-based Hybrid Forward Secrecy for Noise", Trevor Perrin, revision 1, **status `unofficial/unstable`**, dated 2018-11-17. The default branch has three commits, all of 2018-11-18. Open: three pull requests fixing typos (2019, 2024, 2024) and one question (2019); on [#3](https://github.com/noiseprotocol/noise_hfs_spec/pull/3) the author wrote on 2024-08-09 that it looked right and they would get to it.
- **Tokens:** `e1` (a KEM public key, sent "as if it was a static DH public key", with `EncryptAndHash()` if there is a key) and `ekem1` (the ciphertext, sent the same way, then `MixKey(kem_output)`).
- **Names for KEMs: none.** "This document doesn't list any such algorithms". It says only that the DH name section holds the KEM's name after the DH's, "separated by a plus sign". `MLKEM768` is therefore not from it. The Noise specification (revision 34, section 8.2) allows only letters, digits and `/` in an algorithm name, so `ML-KEM-768` would not be a valid one. `MLKEM768` is the name in `snow`'s open [#210](https://github.com/mcginty/snow/pull/210), in a Go fork of `flynn/noise` and in libp2p's work (below).
- **`IK`:** yes, listed in section 5's table: `-> e, es, e1, s, ss` and `<- e, ee, ekem1, se`. **`snow`'s placement agrees**, for `IK`. (The prose of section 5 says the `"hfs"` token goes after the DH where it means `e1`; `snow`'s source notes the same.)
- **Security, all it says:** "Due to the Noise key derivation, even using a weak KEM algorithm will not hurt the security of the protocol. However it's difficult to assess how much security current postquantum algorithms provide." And that KEM public keys are sometimes sent in clear, which matters if the handshake should look like random bytes. It gives no proof and no per-message security properties. The word "hybrid" in it means that both algorithms have to be broken "to decrypt old traffic"; it claims nothing for authentication.
- The Noise specification itself does not define `hfs`; section 8.2 mentions "hybrid" post-quantum forward secrecy only as a possible future use of two names in the DH section.

## Other implementations, and test vectors (`evidence/interop.txt`)

**Two checks against other implementations ran, both without system packages** (`interop.sh`):

1. **A live handshake of the same name,** `IKhfs` with ML-KEM-768, in both roles, with [NLipatov's `feat/IKhfs` branch of `flynn/noise`](https://github.com/NLipatov/noise/tree/feat/IKhfs) at `51551ab` (2026-12-06), which uses Go's `crypto/mlkem` and X25519. Payloads read, handshake hashes equal, a transport message each way. It is a personal fork, linked from [`flynn/noise` issue #55](https://github.com/flynn/noise/issues/55) (opened 2026-12-03, open), not part of `flynn/noise`. Its encapsulation draws from the system, not from its configured source.
2. **libp2p's five seeded vectors** for `Noise_XXhfs_25519+MLKEM768_ChaChaPoly_SHA256`, from [paschal533/pq-noise-artifacts](https://github.com/paschal533/pq-noise-artifacts) at `197ea3f` (2026-12-03, vectors CC BY 4.0), generated by `js-libp2p-noise` with `@noble/post-quantum`: patched `snow` with our `Kem` reproduces all three messages, the handshake hash and both transport keys of each. They are `XXhfs`, not `IKhfs`.

**Others, as read 2026-12-10, not run:**

| implementation | KEMs under `hfs` | state |
|---|---|---|
| [Noise-C](https://github.com/rweather/noise-c) (C) | NewHope, and X448 used as one | last commit read 2023-12-07 |
| [noise-java](https://github.com/rweather/noise-java) | NewHope (by its file names) | not read further |
| [nim-libp2p #2811](https://github.com/vacp2p/nim-libp2p/pull/2811) | ML-KEM-768, `XXhfs` | merged 2026-12-04 |
| [py-libp2p #1310](https://github.com/libp2p/py-libp2p/pull/1310), [rust-libp2p #6481](https://github.com/libp2p/rust-libp2p/pull/6481) | ML-KEM-768, `XXhfs` | open |
| [js-libp2p-noise #665](https://github.com/ChainSafe/js-libp2p-noise/pull/665) | ML-KEM-768, `XXhfs` | closed unmerged |
| [libp2p/specs #727](https://github.com/libp2p/specs/pull/727) (their specification) | ML-KEM-768 | open |

A code search also hit I2P's hybrid specifications and Go code of `NKhfs` with Kyber1024 mirrored from Signal's `libsignal`; neither was read, so what they do is unverified. [Katzenpost's `nyquist`](https://github.com/katzenpost/nyquist) has a KEM handshake, but a search of its Go source found no `hfs` or `ekem1`.

**Test vectors for `hfs`:**

- `snow`'s repository: **none** (no `hfs` entry in the three files of `tests/vectors`).
- Noise-C's `tests/vector/noise-c-hybrid.txt`: 400, 200 with NewHope and 200 with X448, `IKhfs` among them; none for Kyber or ML-KEM. The X448 ones would not run through `snow` as it is: a 56-byte secret against `MAXKEMSSLEN = 32` (from reading; not tried).
- libp2p's five, above. None found for `IKhfs` with ML-KEM-768.
- `cacophony`: no `hfs` found in its repository.

## The Trail of Bits review of `snow`

[The report](https://github.com/trailofbits/publications/blob/bf5f47b1b4a53560e36b81655142329751230883/reviews/2024-03-agilebits-snow-securityreview.pdf), fetched and read as text on 2026-12-10.

- **What:** commissioned by AgileBits; two consultants, four engineer-weeks, 2024-01-08 to 01-22, fix review 03-04 to 03-06. Target: the `snow` repository at **`009411d`** (2023-08-23, 24 commits after v0.9.0).
- **`hfs` and Kyber:** the report **says neither that they were in scope nor that they were not**. The target is the whole repository, and the coverage limitation it names is the cryptographic dependencies. `hfs` appears once, in a `cfg` line of a code figure. Kyber appears once, in the appendix on code quality: the Kyber1024 implementation "uses an internal random number generator for key generation and encapsulation, rather than the resolver-provided RNG". **No finding is about the `hfs` tokens or the KEM handshake.** Its coverage run was `cargo llvm-cov` with no features, which would not have compiled `hfs` (an inference).
- **Findings:** 10: none high, one medium (nonce incremented on a failed decryption), one low (a panic on an invalid PSK index), eight informational. All but two were marked resolved: pre-message ephemeral keys not mixed in, and ephemeral keys not cleared from memory.
- Between `009411d` and v0.10.3, `src/` changed by 1,339 insertions and 899 deletions. 0.10.3 as a whole is not what was reviewed.

## Offering it upstream

Read from [mcginty/snow](https://github.com/mcginty/snow) on 2026-12-10. Nothing was posted there.

- **[#226](https://github.com/mcginty/snow/pull/226), draft, 2026-12-09, by the owner: "Remove older HFS extension"** (+10 −720). Its text: the extension "uses the now-unmaintained pqcrypto libraries and was implemented before the more standardized approaches to hybrid-PQ were in place. Removing this paves the way for a more stable implementation that we can support long-term." It removes the `Kem` trait, `resolve_kem` and `KemChoice` with it, so both of this prototype's routes would go.
- **[#210](https://github.com/mcginty/snow/pull/210), open since 2026-06-14, by a contributor: "Add ML-KEM-768 (FIPS 203) to the HFS extension"** (+189 −3). Same name, `MLKEM768`. Its `Kem` is inside the default resolver and **takes its randomness from the system, ignoring `snow`'s `Random`** (it turns on `ml-kem`'s `getrandom`). The core could not use that implementation as it is; its own resolver could still supply the `Kem`. On 2026-12-07 a co-maintainer wrote there that the maintainers are "having active discussions on the right (and most stable) direction forward for snow's post-quantum support".
- [#223](https://github.com/mcginty/snow/issues/223), 2026-12-03, the owner's statement: pre-shared keys today; "As PQNoise work settles and a clear path is defined, Snow will add implementations".
- [#83](https://github.com/mcginty/snow/issues/83), open since 2020: asks for a source of randomness in `Kem::encapsulate`. [#142](https://github.com/mcginty/snow/issues/142), open since 2022: asks for PQNoise.
- HFS came in with commit `9a5fae8` (2019-08-27).

**What stands in the way of these 4 lines**, as read: #226; a #210 that already adds the same variant; `KemChoice` and `HandshakeModifier` are public enums without `#[non_exhaustive]`, so a new variant breaks an exhaustive match for anyone with `hfs` on; no test of the addition inside `snow`. The 4 lines were not offered to anyone.

## Awkward for the core

From reading `crates/zae-tunnel-core/src/tunnel/noise.rs` and `tunnel.rs`; the core was not changed or built against.

- **`Once`** hands out one draw of the exact length and then fails. HFS takes two draws at each end, so it has to become a buffer handed out in order.
- **The `Kem` needs the same bytes as the `Random`**, because `encapsulate` is handed none. `Resolver(Cell<…>)` has to become a shared, thread-safe source, and answer `resolve_kem`.
- **The randomness is drawn before the protocol may be known.** `End::new` draws `Ephemeral` at the start; a client learns which protocol only with its grant, if the grant names it. The agent also builds its `HandshakeState` there, before the first message arrives, so an agent that serves both protocols cannot choose at that point.
- **Message buffers are sized for 32-byte keys.** `Handshake::write` allocates `KEYS + payload + TAG`, which is payload + 96; HFS needs payload + 1,296 and payload + 1,152. `snow` returns `Error::Input` (test `a_short_buffer_is_an_error`), which `ask` would report as `Error::UnusableGrant`.
- **Message size:** both messages fit the two-byte length and, with this grant, the session's 16 KiB `message_size`.
- `generate` cannot fail, so a short draw is a panic, in WebAssembly too.
- With `hfs` on, `HandshakeState` holds a 4,096-byte array for the peer's KEM key and copies it into a checkpoint at each message (from reading; the core already boxes the state).
- Nothing about the shape with no I/O was awkward: still one message each way, written to and read from a buffer.

## Not done, not checked

- HFS inside the real core, and the core's size.
- Speed: handshake and key generation times were not measured (the `handshakeMs` in the browser's output is one run each).
- Constant-time behaviour of `ml-kem`; zeroizing: the seed on our stack and `snow`'s KEM buffers are not cleared. `ml-kem` 0.3.7's own README says it "has never been independently audited".
- No security review of anything here.
- A live `IKhfs` peer other than the one Go fork.
- #210's code was read, not built.
- Firefox, Safari, a real network, Windows, macOS; 32-bit targets other than `wasm32`; `snow`'s no-std check; its `mise` lint and deny tasks.
