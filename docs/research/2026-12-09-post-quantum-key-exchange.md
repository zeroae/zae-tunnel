# Post-quantum key exchange for what a tunnel carries (issue #191)

Issue #191 asked which post-quantum work belongs in the security review before the first release. That review (#92) was closed and 0.1.0 released on 2026-12-09, before the question was taken up, so it became: what does zae-tunnel do about a recorder of sessions, and when. This note holds what was read and measured on 2026-12-09, at the commit `c17ea9f` of `main`, and what the owner decided in the session of that day. The words are the glossary's: an **encryption protocol** is the way a session with the tunnel layer is encrypted, and a **hybrid key exchange** joins one of today's methods with a post-quantum one. "Hybrid" alone stays AWS's word for how a device becomes a managed node.

## Answer

Two things are encrypted, and they are protected from different recorders.

| What                                                                                                                                               | Encrypted by                                               | Read by a recorder who breaks it                                                                            | Who can record it                                         |
| -------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------- | --------------------------------------------------------- |
| What a tunnel carries: the app's bytes, and the grant in the first message                                                                         | The tunnel layer, today `Noise_IK_25519_ChaChaPoly_SHA256` | All of the session                                                                                          | Anyone between the ends, AWS's session service among them |
| Each connection to the broker and to AWS: tokens, the grant on its way, who reaches which tunnel and when, and the tunnel layer's ciphertext again | TLS                                                        | Short-lived secrets, and who reached what; of a tunnel's bytes nothing until the tunnel layer is broken too | Someone on the network path, and not AWS, where TLS ends  |

The promise of ADR 0003, that AWS's session service cannot read what a tunnel carries, rests on X25519 alone. Someone who keeps a session today and can break X25519 later reads it. TLS does nothing about that, because AWS is inside it. So the work is a second encryption protocol with a hybrid key exchange, and the rest is left for later issues.

## What the owner decided

On 2026-12-09, in the order the questions were put. Each was put as a question and answered by the owner. Decisions 3, 4, 5, 6, 8 and 13 are as first made: [the two prototypes changed them](#what-the-two-prototypes-changed) the next day, and ADR-0003-001 holds the decision as it stands.

1. **The promise extends to a recorder.** ADR 0003's promise is to hold against someone who records a session today and breaks X25519 later, AWS's session service included.
2. **The handbook does not say so yet.** The architecture page states the limit in the release that ships the second encryption protocol: what today's does not promise against a recorder, and what the new one does. Not in 0.1.1.
3. **Elliptic curves are planned for as possibly weak to a classical attack,** without evidence either way (see [what the statements say](#what-the-outside-statements-say-and-do-not)). So the post-quantum half of the new protocol must also prove the agent to the client, and not only hide the bytes.
4. **What the new encryption protocol must do.** No added round trip: the client's first message still carries the grant. The grant in that message is hidden from a recorder too, for which each tunnel's key gains an ML-KEM half that the broker vouches for. The pairing is X25519 with ML-KEM-768, as TLS's X25519MLKEM768 pairs them. An existing tunnel gains its second half when its upgraded agent next reports, with no new registration.
5. **`snow` is extended, and `clatter` checks it.** The prototype extends `snow` to speak the hybrid IK handshake that `clatter` specifies (`Noise_hybridIK_25519+MLKEM768_ChaChaPoly_SHA256`), with ML-KEM from RustCrypto's `ml-kem`, so that the build stays small. `clatter` is in the tests alone, as a second implementation that ours completes a handshake with in both directions, and its size for WebAssembly is recorded. TLS 1.3 with raw public keys is not measured again.
6. **The extended `snow` is a crate of this workspace,** published with the others, holding `snow`'s source at a pinned version and our additions. The daily upstream check watches for new releases of `snow`, and the additions are offered upstream.
7. **Requiring the hybrid key exchange is per tunnel, on the device.** The agent then neither reports nor accepts today's protocol for that tunnel. The broker enforces nothing: it matches lists, so a compromised broker cannot lower what a device requires. A client has no option of its own, and reports which encryption protocol a session uses.
8. **Two steps.** The new protocol first ships opt-in: the agent lists it second, and a device can require it. It is listed first only after a written review of our own, as #92 was, with the tests against `clatter` and a test that a session is no weaker than today's when the KEM's secrets are known to the attacker. No outside audit is a condition. The handbook says what has been audited and what has not.
9. **An ADR supersedes ADR 0003** when the prototype closes: the extended promise, the tunnel key's second half, the second encryption protocol.
10. **The effort is an epic of its own,** aimed at 0.2.0, started by a prototype ticket, and no 0.1.x release waits for it.
11. **Only what a tunnel carries is in it.** TLS on the connections to the broker and to AWS is a later issue, with its approach left open. A second, ML-DSA signature on the grant is a later issue too. Cognito's tokens and the node's key are AWS's to change and are recorded [below](#the-signers), with no issue.
12. **Two words for the glossary:** Encryption protocol, and Hybrid key exchange.
13. **Old brokers.** Any mix of old and new broker, agent and client still opens a session with today's protocol, unless the tunnel requires the hybrid key exchange. An agent lists the new protocol only once its broker has taken the tunnel's ML-KEM half. Where a tunnel requires it and the broker or the client is too old, the client is told which part to upgrade. The reason is in [the code](#what-the-code-does-today): a 0.1.0 broker would grant a protocol whose key it cannot hand over.
14. **Today's protocol stays.** No date for removing `Noise_IK_25519_ChaChaPoly_SHA256`, and a new tunnel does not require the hybrid key exchange by default; both looked at again at the written review.
15. **The order.** The prototype, the owner's reaction to it, the ADR, the spec, its tickets. Whether the grant names the client's larger key in full or by its thumbprint is for the prototype.

## What the two prototypes changed

Both are on the branch `prototype/hybrid-key-exchange`, never merged, each with a `RESULTS.md`: the folder `prototype/hybrid-key-exchange/` for #298 and `prototype/hybrid-forward-secrecy/` for #306. No AWS was involved in either.

**The first (#298) built decision 5,** and it works: `snow` 0.10.3 with 494 lines added and 8 removed completes `Noise_hybridIK_25519+MLKEM768_ChaChaPoly_SHA256` with `clatter` 2.3.0 in both directions, and as the client in headless Chromium. Its handshake messages are 4,168 and 3,424 bytes with a 600-byte payload in the first, against 696 and 48 today. It also found that `clatter`'s RustCrypto ML-KEM does not compile in one dependency graph with `ml-kem` 0.3, that `clatter`'s second message carries an ephemeral ML-KEM key of 1,184 bytes that nothing uses, and that a grant's `cnf` holds one key (RFC 7800), so a client's ML-KEM half would need a claim beside it.

**The owner then asked why it could not follow Noise,** and decided on 2026-12-10 that it should. The handshake of decision 5 is `clatter`'s design. It was chosen for the two things decisions 3 and 4 ask that Noise's own extension, KEM-based Hybrid Forward Secrecy, does not do: the grant in the first message hidden from a recorder, and the agent proven to the client by more than X25519. Both need a static ML-KEM key, and with it a second half of every tunnel's key in the report, the broker's record, the session's answer and the grant. Weighed against that: a recorder who later breaks X25519 learns from a grant who reached which service, and not what was sent; and proving the agent by ML-KEM matters only against someone who breaks X25519 today, who could forge a grant as well (#300).

**The second (#306) measured Noise's extension,** `Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256`, with every key as it is today:

- It works natively and in headless Chromium, through `snow` 0.10.3 unchanged, with its feature `hfs` and an ML-KEM-768 of RustCrypto's `ml-kem` in a resolver outside `snow`, which draws its randomness from the resolver's source. `snow` takes the protocol's full name with Kyber1024 standing in for the KEM; a copy of `snow` with four lines of parsing added gives the same bytes.
- Messages, with a 600-byte payload in the first: 1,896 and 1,152 bytes. Random bytes drawn: 96 at the client and 64 at the agent, against 32 each today.
- What a reader of a recorded session opens, on one session, as a check of the wiring and not a proof:

  | The reader holds                      | Client's key | First payload | Second payload | Transport |
  | ------------------------------------- | ------------ | ------------- | -------------- | --------- |
  | Every ML-KEM secret, no X25519 result | no           | no            | no             | no        |
  | Every X25519 result, no ML-KEM secret | opens        | opens         | no             | no        |
  | The same reader, of today's protocol  | opens        | opens         | opens          | opens     |

- libp2p's five test vectors for `XXhfs` with ML-KEM-768 reproduce byte for byte, and a handshake of `IKhfs` completed in both roles with a Go implementation, [a personal fork of `flynn/noise`](https://github.com/NLipatov/noise/tree/feat/IKhfs).

| A small client for WebAssembly                        | Raw     | Gzipped |
| ----------------------------------------------------- | ------- | ------- |
| Today: unmodified `snow`, today's protocol            | 117,757 | 42,362  |
| Unmodified `snow`, today's protocol and the `hfs` one | 154,835 | 55,148  |
| `snow` with four lines added, the same two            | 153,214 | 54,815  |
| #298: extended `snow`, today's and `clatter`'s hybrid | 161,150 | 57,514  |
| #298: `clatter` alone, its hybrid only                | 120,642 | 42,137  |
| #298: unmodified `snow` and `clatter`, both protocols | 213,638 | 71,010  |

**What was read for #306:**

- The extension's specification is revision 1 of 2018-11-17, marked unofficial and unstable. It lists `IKhfs`, and `snow`'s placing of the tokens agrees with it. It names no KEM, so `MLKEM768` is the name other implementations use and not the specification's. Its one claim of security is that a weak KEM does not weaken the protocol.
- `snow`'s maintainer opened a draft on 2026-12-09 that removes `hfs` and its `Kem` trait, to make way for "a more stable implementation" ([mcginty/snow#226](https://github.com/mcginty/snow/pull/226)); it was open and unmerged on 2026-12-10. His stated direction ([mcginty/snow#223](https://github.com/mcginty/snow/issues/223), 2026-12-03) is pre-shared keys for now and PQNoise once that work settles. That issue says the private briefings are "presumably" about the elliptic curve discrete logarithm problem. An open pull request adds ML-KEM-768 to `hfs` under the name used here ([mcginty/snow#210](https://github.com/mcginty/snow/pull/210)), with its randomness from the system, and libp2p's people say there that four of their implementations complete this handshake with each other.
- The Trail of Bits review of `snow` read the commit `009411d` of 2023-08-23, and does not say whether `hfs` was in its scope. No finding of it is about the `hfs` handshake.
- For the core, from reading it and not from building against it: its `Once` hands out one draw and `hfs` needs two at each end; the randomness is drawn, and the agent's handshake built, before the protocol may be known; the buffer of a handshake message is sized for the payload and 96 bytes, where `hfs` needs 1,296 and 1,152; and too few random bytes for the ML-KEM key is a panic, because `snow`'s `generate` returns no error.

**What the owner decided on it,** on 2026-12-10, which ADR-0003-001 records:

- **Decisions 3 and 4:** the new encryption protocol follows Noise's extension. No key changes, the broker keeps nothing new, the grant in the first message is not hidden from a recorder, and the agent is proven by X25519 as today. A protocol with a static ML-KEM key can be added later, since a grant names its encryption protocol.
- **Decisions 5 and 6:** `snow` is neither extended nor copied. The core depends on `snow` as published, at exactly 0.10.3 with `hfs`. If `snow` removes `hfs`, the pin stays for as long as this protocol ships; if the pin stops being tenable, `snow`'s source goes into a crate of this workspace then; and whatever `snow` ships next is a third encryption protocol.
- **Decision 8:** the review's tests are libp2p's vectors reproduced byte for byte and the test of what each reader opens, in place of the tests against `clatter`, which has no `hfs`.
- **Decision 13:** nothing waits on the broker. A broker of 0.1.0 keeps and matches a protocol's name it does not know, and has no key to hand over that it lacks.

Not done by either prototype: a run inside the real core, the core's own size, any measurement of speed, constant-time behaviour and the clearing of the new secrets, any browser but Chromium. `ml-kem` says of itself that it has never been audited.

## What the outside statements say, and do not

Both pages are later than what the reading agent knew of its own, and were read as a tool's summary of the page, not as its text.

- **NIST, 2026-12-03** ([statement](https://www.nist.gov/pqc/nist-statement-implications-recent-research-cryptographic-security)). It answers reports from Anthropic and the NSA, says NIST assessed Anthropic's research and stays confident in its post-quantum standards, and tells organisations to bring their migrations forward, the high-risk systems first. A more aggressive timeline for deprecating quantum-vulnerable encryption is to come, with no date. As summarised it names no algorithm and says nothing of hybrid key exchange.
- **Anthropic and OpenAI, 2026-12-05** ([joint statement](https://www.anthropic.com/news/joint-statement-cryptography)). Researchers testing unreleased models found weaknesses in the mathematics of "some internet cryptography". It names no algorithm, says the findings do not touch NIST's post-quantum standards, which rest on other mathematics, and that Anthropic's lattice papers are unrelated. Both companies bring their own migrations forward to the first half of 2027. Access to the findings is restricted.
- **The lattice result** is `lattices/` of [`anthropics/formal-math`](https://github.com/anthropics/formal-math), at `6bb031d` of 2026-12-02: four papers, among them quasi-polynomial quantum algorithms for integral and module lattices, formalised in Lean. Its README says: "The results are asymptotic, and the algorithms are not practical for the parameter sets of ML-KEM and ML-DSA."
- **Nothing public on elliptic curves was found.** No repository `anthropics/foundational-math` exists for the owner's sign-in. In `anthropics/formal-math`, "elliptic" appears only as the elliptical Gaussian noise of the lattice papers, and no branch, pull request or issue names elliptic curves or discrete logarithms. `anthropics/fermats-last-theorem` (September 2026) holds elliptic curves as number theory; a search of it finds no ECDLP, Curve25519 or cryptography.

What follows from it: if the unnamed weakness is in today's elliptic curves or RSA, the risk is not only a recording read years later, but a forgery made now. That is why decision 3 plans for it, and why the grant's signature has an issue of its own.

## What the code does today

- **An encryption protocol is chosen by lists.** `Protocol` is `NoiseIk` or `Unknown(String)` (`crates/zae-tunnel-grant/src/lib.rs:40-47`), so a name of a later release is kept and not refused. The core's list is `PROTOCOLS` (`crates/zae-tunnel-core/src/tunnel.rs:124`), which the client offers (`crates/zae-tunnel-client/src/session.rs:300`), the agent reports (`crates/zae-tunnel-agent/src/node.rs:193`) and the WebAssembly build reads (`crates/zae-tunnel-wasm/src/lib.rs:621-622`).
- **The agent's order wins.** The broker takes the first of the agent's list that the client offers (`crates/zae-tunnel-broker/src/sessions.rs:109-114`), and answers 409 `protocol_unsupported` where none is. It writes the choice into the grant.
- **Both ends refuse a grant for a protocol they do not speak:** the client at `tunnel.rs:1239-1241`, the agent at `crates/zae-tunnel-core/src/tunnel/agent.rs:78-80`.
- **Nothing narrows the list** but what the agent reports: no setting of a deployment, an owner or a device.
- **Every key is a 32-byte X25519 key.** `PublicKey([u8; 32])` as a JWK of `OKP` and `X25519` (`crates/zae-tunnel-grant/src/key.rs:7-46`) is the report's `public_key`, the broker's record, the session request's `client_key`, the answer's `tunnel_key` and the grant's `cnf`. A larger key is refused where it is read. The limits around them are not in the way: a request's body is at most 4,096 bytes, a report's 32 KiB, a handshake's buffer 16 KiB, a Noise message 65,535 bytes.
- **The handshake.** The first message's payload is the grant and nothing else (`tunnel.rs:1048`); the second's is empty, or the reason the agent refuses (`tunnel.rs:1139-1140`).
- **A 0.1.0 broker and a later agent.** `TunnelReport` (`crates/zae-tunnel-types/src/report.rs`) does not refuse a field it does not know, and the broker stores a protocol's name it does not know. So a 0.1.0 broker would take a report that lists a new protocol, drop the key's new half, and grant the new protocol to a client that offers it, with no ML-KEM key to hand over.

## The libraries

- **`snow` 0.10.3** is about 4,000 lines, its handshake's state machine 582 (`handshakestate.rs`). It has a `Kem` trait and a resolver for one, behind the feature `hfs`, which adds a KEM to the ephemeral keys alone (the tokens `e1` and `ekem1`), and whose list of KEMs is a closed enum of Kyber1024, through `pqcrypto-kyber`. It has no token for a static KEM key, which decision 4 needs. Whether `hfs` builds for WebAssembly was not checked.
- **`clatter` 2.3.0** (2026-08-30) says of itself: pure Rust, `no_std`, after the PQNoise paper, with ML-KEM-512, 768 and 1024 through RustCrypto's `ml-kem`, and "has not received any formal audit". Its `HybridHandshake` joins the DH and the KEM operations of a pattern in the same messages, and its README specifies them and their names. Its size for WebAssembly was measured for #298, [above](#what-the-two-prototypes-changed).
- **PQNoise** (Angel, Dowling, Hülsing, Schwabe, Weber, CCS 2022, [eprint 2022/539](https://eprint.iacr.org/2022/539)) proves its patterns confidential and authentic in a model of its own. The Noise project's own extension, [KEM-based Hybrid Forward Secrecy](https://github.com/noiseprotocol/noise_hfs_spec), is what `snow`'s `hfs` follows, and has no release. No newer revision of Noise or IETF draft for a post-quantum Noise was found.
- **A patch is no way to ship it.** Every crate of `crates/` goes to crates.io (`Cargo.toml:19-21`), and a published crate takes no patched or git dependency. Hence decision 6.
- **`clatter` was never weighed against `snow`.** The fact-finding of #27 compared TLS through `rustls` with Noise through `snow`, the only Noise library it tried, and nothing then asked for a post-quantum handshake.

**`snow` has been audited.** Its README cites a [security review by Trail of Bits](https://github.com/trailofbits/publications/blob/bf5f47b1b4a53560e36b81655142329751230883/reviews/2024-03-agilebits-snow-securityreview.pdf) of March 2024. ADR 0003's consequences, `docs/architecture.md:55` and the security review of #92 say it has had no formal audit. What it covered was read for #306, [above](#what-the-two-prototypes-changed).

## TLS, for the later issue

The owner left TLS out of this effort and its approach open. What was measured, so that the issue starts from it:

- **`ring` has no ML-KEM.** All TLS of the native programs is built in `crates/zae-tunnel-native/src/https.rs:31-50` with `rustls::crypto::ring::default_provider()`, and the broker's Lambda names `CryptoMode::Ring` (`crates/zae-tunnel-broker/src/main.rs:75-77`). The notes of rustls 0.23.48 deprecate that function, as summarised by the reading agent; the workspace holds 0.23.47.
- **With `aws-lc-rs` the native programs build,** by a change of seven lines in five files, and `zae-tunnel` in release grows from 14,141,344 to 15,658,816 bytes. The feature `prefer-post-quantum` has to be named: without it rustls 0.23.47 lists X25519MLKEM768 last. No test or lint was run on the change. `ring` stays in the lock, for the node key's RSA-PSS and the HMAC of the agent.
- **AWS's endpoints take the hybrid group.** On 2026-12-09, from an arm64 Linux machine, a handshake with that configuration and no request negotiated TLS 1.3 with X25519MLKEM768 at `kms`, `dynamodb`, `ssm` and `ssmmessages` of `us-east-1`. Issue #191 records the same of SSM, SSM Messages and KMS on 2026-12-07, and that the broker's own hostname chose X25519 for the same offer.
- **The broker's own hostname is an HTTP API** (`packages/zae-tunnel-cdk/src/broker.ts:498`, `:557-563`), for which AWS documents no post-quantum policy; it documents them for REST APIs' custom domains (`SecurityPolicy_TLS13_1_2_PQ_2025_09` and its kin) and for CloudFront. The browser client's TLS is the browser's.
- **The Lambda does not build as `build-lambda.mjs` stands.** `aws-lc-sys` is compiled against the host's glibc headers and fails at link for `aarch64-unknown-linux-musl` (`undefined symbol: __memcpy_chk`, `__isoc23_strtol`). It built with the target's musl headers given to `cc` or to clang by hand: 29,036,360 bytes against 27,637,848 today, zipped 7,475,767 against 6,851,394.
- **One way that was tried, and is not chosen:** `zig cc` 0.17.1, which carries musl's headers, built it with no headers given, behind a wrapper that drops the `--target=` flag the `cc` crate adds and passes `-fno-sanitize=undefined`. It built today's `ring` Lambda too. Only arm64 Linux was tried; zig is a download of 98 MB.
- **Not tested:** an x86 Linux, macOS or Windows host; a machine with no `cmake` (the build did not use the one it had); Windows x64, where `aws-lc-sys`'s source says a C compiler does with the prebuilt NASM objects that rustls's feature turns on.

## The signers

Not encryption, and nothing a recorder gains from: they say who is let in. Someone who could forge one gets in at once.

| Signer                                                                                                    | Algorithm         | Whose to change | A way forward                                                                                                                                                                                             |
| --------------------------------------------------------------------------------------------------------- | ----------------- | --------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| The grant (`packages/zae-tunnel-cdk/src/broker.ts:267-271`, `crates/zae-tunnel-grant/src/keys.rs:85-139`) | ES256, a KMS key  | Ours            | KMS has had ML-DSA keys since 2025-06-13 (`ML_DSA_44`, `65`, `87`). A JOSE `alg` for ML-DSA is in `draft-ietf-cose-dilithium`, sent to the RFC Editor in November 2025; its RFC number was not confirmed. |
| A person's sign-in tokens                                                                                 | RS256, Cognito    | AWS's           | Nothing found that AWS has said.                                                                                                                                                                          |
| A managed node's identity (`crates/zae-tunnel-agent/src/key.rs:21`)                                       | RSA-2048, RSA-PSS | AWS's           | The key is the size AWS's agent makes. Nothing found that AWS has said.                                                                                                                                   |

A forged grant reaches any tunnel of a deployment, which is why the grant's signature moves up the day a weakness in P-256 is named.

## Not checked

- The text of the two statements, beyond a tool's summary of each.
- Whether the extended handshake fits the core's shape with no I/O, its size in the browser build, and its round trips: the prototype's question.
- Whether Cognito's endpoints or API Gateway's default `execute-api` address take a hybrid group.
- What the Trail of Bits review of `snow` covered.
