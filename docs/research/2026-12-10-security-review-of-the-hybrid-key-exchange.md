# The security review of the hybrid key exchange (issue #320)

Read on 2026-12-10, at the commit `3ef1ba9` of `e3/310-hybrid-key-exchange`, which has tickets #314 to #319 of spec #310 merged on `main`. It is a reading of the code against what spec #310 and ADR-0003-001 decide, and against what the handbook promises, with the advisories of RustSec and measurements of size and time. Nothing in it was run against AWS. It comes before any agent lists the second encryption protocol, `Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256`, first (ADR-0003-001, decision 10; spec #310, decision 19), as the review of #92 came before the first release, and it takes that review's form: each finding below is filed as an issue labelled `security` and `origin:review`, a sub-issue of #320, and says whether it must be fixed before the order changes.

## Answer

The second encryption protocol holds as ADR-0003-001 says, and nothing found here stands in the way of listing it first. `snow` is given the protocol's full name to hash, with its own Kyber1024 standing in only where it parses which KEM, and the core's resolver gives it RustCrypto's ML-KEM-768 whatever it asks; every random byte of a handshake, the ML-KEM seed and the encapsulation's among them, comes from the core's one source, which each binding fills from the operating system or `crypto.getRandomValues`. The agent's core reads a first message with each protocol its tunnel accepts, the one it prefers first, and admits a grant only for the protocol that opened the message, so neither the broker nor anyone between can lower what a device requires. `snow` 0.10.3 and `ml-kem` 0.3.7 have no advisory open against them. The core's browser build grows by 6 %, and a handshake of the second protocol costs 8 % more time natively and 11 % more in a browser.

Four findings, none of them to be fixed before the order changes:

| #   | Finding                                                                                                                                               | Before the order changes    | Issue |
| --- | ----------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------- | ----- |
| 1   | A tunnel set to `hybrid` takes a session of either protocol where its list cannot be read as the agent starts, and an older program drops the setting | No                          | #324  |
| 2   | The handbook says a tunnel set to `hybrid` takes no session without it; a plain session to a service with plain access has no encryption at all       | No (the pages before 0.2.0) | #325  |
| 3   | The core leaves a handshake's drawn bytes, and the ML-KEM seed, randomness and shared secrets it copies, in memory after use                          | No                          | #326  |
| 4   | The architecture page's sentence on `snow`'s audit holds only as worded: the reviewed commit is 91 commits before 0.10.3                              | No                          | #327  |

## How it was read

- Ticket #320 and spec #310, its Problem Statement, Solution, Implementation Decisions and Testing Decisions; ADR-0003-001; the research note `docs/research/2026-12-09-post-quantum-key-exchange.md`; and the review of #92, `docs/research/2026-12-08-security-review-before-the-first-release.md`, whose form this one takes.
- The diff of `3ef1ba9` against `main` (`793f1e5`): the core's `crates/zae-tunnel-core/src/tunnel/noise.rs`, `tunnel.rs`, `tunnel/agent.rs` and `tunnel/error.rs`; the grant's `Protocol`; the agent's `encryption.rs`, `services.rs`, `server.rs`, `tunnel.rs` and `agent.rs`; the command `crates/zae-tunnel/src/encryption.rs`; the broker's one change; the bindings (`crates/zae-tunnel-native/src/driver.rs`, `crates/zae-tunnel-wasm/src/lib.rs`, `packages/zae-tunnel/src/core.ts`, `crates/zae-tunnel-python`); and the pages it changed.
- The source of `snow` 0.10.3 and `ml-kem` 0.3.7 as Cargo's registry holds them, and `snow`'s history on GitHub (`mcginty/snow`).
- `cargo-audit` 0.23.0, as `scripts/ci/install-cargo-audit.sh` pins it, against `Cargo.lock` at `3ef1ba9`, with the RustSec advisory database at its commit `b6bd079` of 2026-12-10, which loaded 1,640 advisories.
- The things the earlier implementers left for this review, named in the ticket's brief, each judged below and not taken on trust.

## The review is a document in the repository

It is this note, in `docs/research/` for the reason the first one gave: that is where the repository keeps a dated reading that the code is checked against, and the handbook's build leaves it off the site (`mkdocs.yml`, `exclude_docs`). The architecture page links to it.

## The resolver, and how `snow` is given the KEM

`snow` 0.10.3 knows one KEM, Kyber1024, by a closed enum, so it cannot parse `MLKEM768` in a protocol's name. `params` (`crates/zae-tunnel-core/src/tunnel/noise.rs:279-286`) has it parse the name with `+Kyber1024_` in place of `+MLKEM768_`, then puts the real name back in the `NoiseParams` it builds with. What that rests on, each checked in `snow`'s source:

1. **The name hashed is the real one.** `HandshakeState::new` initializes the symmetric state from `params.name` (`snow` 0.10.3, `src/handshakestate.rs:89`), so the handshake hash starts from `Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256`. The tokens come from the parsed pattern, `IKhfs`, which does not depend on the KEM.
2. **Which KEM is used is the resolver's.** The builder asks the resolver for a KEM only where the parsed parameters name one (`src/builder.rs:305-315`), so the first protocol gets none. The core's `resolve_kem` (`noise.rs:198-204`) ignores the choice and gives `MlKem`, its own ML-KEM-768 from `ml-kem`, whose lengths (1,184, 1,088 and 32 bytes) `snow` reads from it and not from the enum. `snow`'s fixed buffers for a KEM are 4,096 bytes for a key and a ciphertext and 32 for a secret (`src/constants.rs:18-22`), so ML-KEM-768 fits them.
3. **Nothing else reads the stand-in.** `snow` uses `params.kem` only for the builder's question. The only two names the core builds with are its two constants (`noise.rs:55-75`), so no name reaches `params` that the resolver's ML-KEM-768 does not fit.
4. **The bytes are a `snow` that knew the name.** libp2p's five vectors for `XXhfs` with ML-KEM-768 reproduce byte for byte through `params` and the resolver, message by message, the handshake hash and both transport keys (`the_resolver_and_snow_reproduce_libp2ps_vectors_for_xxhfs_with_ml_kem_768`, `noise.rs:571-638`), and the prototype of #306 completed `IKhfs` with a Go implementation in both roles. The test of what each reader of a recording opens (`crates/zae-tunnel-core/tests/readers.rs`) reads a session with a symmetric state of its own, written from the Noise specification, and shows that a reader with every X25519 result and no ML-KEM secret opens the first message and nothing after it.

`snow` cannot be told of a failure when it asks the KEM for a key (`Kem::generate` returns nothing): `MlKem::generate` (`noise.rs:234-243`) leaves a key of zeros where too few bytes were drawn, and `Handshake::write` (`noise.rs:366-373`) turns the source's note that it ran short into `snow::Error::Rng`, so the message is never sent. The tests `snow_takes_what_was_drawn_in_order_over_more_than_one_draw` and `a_handshake_that_asks_for_more_random_bytes_than_were_drawn_ends_the_session` show both ends ending with `TooFewRandomBytes` and sending no message of the handshake, for either protocol. `snow` would panic at `Token::Ekem1` if a state with the KEM's tokens had no KEM (`src/handshakestate.rs:304`, `:440`, `unwrap`); the resolver always gives one, so it cannot.

An ML-KEM public key that a client sends is checked by `EncapsulationKey::new` (`ml-kem` 0.3.7, `src/encapsulation_key.rs:32-36`) before the agent encapsulates to it; one that fails is `snow::Error::Kem`, and the agent's core ends the session as `Unreadable` after it has checked the grant (`tunnel.rs:1165-1169`). An ML-KEM ciphertext that does not decapsulate gives the implicit rejection's key of FIPS 203, chosen in constant time (`src/decapsulation_key.rs:187-194`), and so a handshake that fails at the next tag.

## Every secret's randomness is the core's

A core takes one source of randomness, a function that fills bytes, when it is made (`Tunnel::new`), and nothing of a handshake has another. At `3ef1ba9` the client's core draws its own key when it is made, and what its handshake takes once its grant names the protocol (`tunnel.rs:556-570`): 32 bytes for the first protocol, 96 for the second (its ephemeral key and the 64-byte seed of its ML-KEM key). The agent's core draws once a first message has opened under one protocol (`noise.rs:330-356`): 32 or 64 (its ephemeral key and the 32 bytes an encapsulation takes). `Drawn` (`noise.rs:122-175`) is all that `snow` and the resolver's ML-KEM are given in place of a source: `resolve_rng` hands it to `snow`, which draws the ephemeral key and the ML-KEM key's seed from it in order, and `MlKem::encapsulate` takes its 32 bytes from the same. `ml-kem` is built with `hazmat`, for `encapsulate_deterministic`, and without `getrandom`; `snow` without `use-getrandom`; and `cargo tree -p zae-tunnel-core --target wasm32-unknown-unknown` holds no `getrandom` at all, only `rand_core`'s traits. The test `readers.rs` takes every secret of a session from what its source drew, so a secret drawn elsewhere would fail it.

| Binding                                                     | Where the core's randomness comes from                                                                                                                                                          | Drawn after the core is made                                                                                                        |
| ----------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------- |
| Rust (`zae-tunnel-client`, the command line, and the agent) | `getrandom::fill`, the operating system's, which panics rather than give nothing (`crates/zae-tunnel-native/src/driver.rs:72-74`)                                                               | Yes, and the same function is called each time                                                                                      |
| Python                                                      | The Rust client's: the package wraps `zae-tunnel-client`                                                                                                                                        | As the Rust client                                                                                                                  |
| Node and the browser                                        | `crypto.getRandomValues`, bound once as the module loads (`packages/zae-tunnel/src/core.ts:20`, #242), and imported by the WebAssembly as `zae.random` (`crates/zae-tunnel-wasm/src/lib.rs:56`) | Yes. The binding refuses a source that gives one byte over and over when it makes a core, which draws the client's key from it then |

The first release's review found each binding giving its core its randomness once; since #314, a core draws from it later too, at the grant or the first message. Each binding's source is a function that can be called at any time, so nothing changed in what reaches a secret.

## The ML-KEM secrets

**Whether they are cleared.** `ml-kem` is built with its feature `zeroize`, so a `DecapsulationKey`, which `MlKem` holds boxed, clears itself when it is dropped (`src/decapsulation_key.rs:158-173`), as `snow` drops the KEM when the handshake completes. Nothing else is cleared: the seed and the encapsulation's randomness that `MlKem` copies onto the stack, the shared secret it copies into `snow`'s buffer, and `Drawn`'s pool, which keeps every byte it handed out until the handshake is dropped and then frees it as it is. `snow` 0.10.3 has no `zeroize` in its source at all, so its own ephemeral key and the buffer it hands the KEM's shared secret through are not cleared either. This is [finding 3](#3-the-core-leaves-a-handshakes-drawn-bytes-and-the-ml-kem-seed-randomness-and-shared-secrets-it-copies-in-memory-after-use). It is not a reason to wait: the first release's review said the same of the X25519 keys (`SecretKey` has no `Drop`), it matters only to whoever can read the process's memory, and the hybrid key exchange's promise is about a recorder, who cannot.

**What `ml-kem` says of constant time.** Its README makes no claim of constant time and says the implementation "has never been independently audited". Its code chooses the implicit rejection's key and compares the re-encrypted ciphertext with `ctutils` (`src/decapsulation_key.rs:193`), and its last three releases, all of 2026-12-08, are about time: 0.3.5 avoids an operand-dependent time in `Compress_d` on Cortex-M3, and 0.3.7 multiplies secret coefficients in a fixed number of steps on plain RV32I, where the compiler's software multiply exposed secret-dependent time. Neither is a target the core ships for: the native programs are x86-64 and arm64, and the browser's WebAssembly multiply is the machine's. More to the point, each ML-KEM key of this protocol is the client's for one session and is decapsulated once, and each encapsulation at the agent uses fresh randomness, so an attack by timing, which needs many decapsulations under one key, as KyberSlash did, has one to measure. Not a finding.

**`ml-kem` is required as `0.3.7`, not `=0.3.7`.** That is right, and the opposite of `snow`'s pin on purpose. `snow` is pinned exactly because a later release may drop `hfs` (ADR-0003-001, decision 7). A later `ml-kem` 0.3 is the same API, and its last three releases were fixes of timing; `0.3.7` keeps out every version with those flaws, the lock holds 0.3.7, a change of the lock shows in a pull request, and the vectors test fails on any change of the bytes. Not a finding.

## The agent's reading of a first message under two protocols

Nothing travels before the handshake that names its protocol (spec #310, decision 6), so `Handshake::agent` (`noise.rs:330-356`) reads the client's first message with each protocol its tunnel accepts, the one it prefers first, each with a handshake state of its own that is dropped when the read fails, and goes on with the one that opens it. A protocol's name is hashed into its handshake, so a message of one fails the other's first tag: no state is reused across the attempts, so RUSTSEC-2026-0626, of a cipher state not rolled back after a failed read, could not reach it either. A message opens under none of them, or the tunnel accepts no protocol the core speaks, and the session ends as `Stranger::FirstMessage`, with nothing said. Only then does the agent draw what its answer takes.

The grant is admitted only for the protocol that opened the message: `Agent::admit` (`crates/zae-tunnel-core/src/tunnel/agent.rs:78-90`) ends the session as `Stranger::AnotherProtocol` where the grant names a protocol the core speaks other than the message's. A downgrade by someone between the ends would need a grant for the first protocol naming the client's key, which only the broker signs, and a client of ours builds its handshake for the protocol its grant names (`tunnel.rs:556-570`). The broker's further grants name the protocol it recorded for the session (`crates/zae-tunnel-broker/src/sessions.rs:215`), so a further grant never names another than the session's. Tests: `crates/zae-tunnel-core/tests/tunnel.rs` and `crates/zae-tunnel/tests/joined/encryption.rs`.

**A grant for a protocol the core speaks but not the message's is closed with nothing said, and one for a protocol it does not speak is refused with `protocol_unsupported`.** The ticket's brief asked whether that difference is right. It is, and neither path is one that a client of ours takes: a client builds its handshake for its grant's protocol and refuses a grant for one it does not speak (`usable`, `tunnel.rs:1267`), so a grant naming another protocol than the message's is from something else, and stays silent as every check of the first release that a stranger fails does; and the refusal for a protocol the core does not speak comes after the grant's signature, key and tunnel are checked, as in the first release, for a client the broker vouched for. With the second protocol the refusal is reached by no client of ours at all, since an agent can open a message only in a protocol it speaks. Not a finding.

**What it costs.** Once an agent lists the second protocol first, every first message of the first protocol is read with the second before it opens: one X25519 more for the agent, about 50 µs natively ([Time](#time)).

## The requirement on a device, from the command to the core's refusal

- **The command** (`crates/zae-tunnel/src/encryption.rs`) changes the tunnel's own list on the device (`OwnList::set_encryption`, `crates/zae-tunnel-agent/src/services.rs`), with no sign-in, and changes nothing where the tunnel is not registered (`encryption.rs:47-53`): nothing of it is asked of the broker. It says so, with the command to run at the device.
- **The agent** reads the list at each look, every 2 s by default (`crates/zae-tunnel-agent/src/agent.rs`, `Settings::look`), and sends the setting on a channel that each session's server and the reporting task hold (`agent.rs:486`). A session's core is given `Encryption::protocols()` when it is made (`server.rs:222`); a change reaches the session's core as `Input::Protocols` (`server.rs:285-289`), and one made between the two is not lost, because the server's own receiver never marks a value seen and each session clones it. The core of a session in another protocol ends with `NotAccepted` (`tunnel.rs:581-590`); one still waiting for a first message reads it with the new list.
- **The report** names the protocols that the tunnel accepts (`crates/zae-tunnel-agent/src/tunnel.rs:240`), `Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256` alone for `hybrid` (`crates/zae-tunnel-agent/src/encryption.rs:37`), and the broker is told nothing else.
- **The broker cannot lower it.** It takes the first of the agent's list that the client offers (`sessions.rs:110-114`) and signs it; a broker that signed the first protocol for a tunnel set to `hybrid` gets a session whose first message the agent's core cannot read, closed with nothing said. The joined test `a_broker_that_grants_the_first_protocol_to_a_tunnel_set_to_hybrid_gets_no_session` and the npm package's `an agent's core whose tunnel accepts the second encryption protocol alone takes a session of it and none of the first` show it.
- **Where it fails open.** At its start, before any list has been read, the agent takes a tunnel as `any`, and a program older than 0.2.0 that rewrites the list drops the setting: [finding 1](#1-a-tunnel-set-to-hybrid-takes-a-session-of-either-protocol-where-its-list-cannot-be-read-as-the-agent-starts-and-a-program-older-than-020-that-writes-the-list-drops-the-setting). The brief's note that "an agent that starts with an unreadable settings file treats its tunnel as `any`" is so, and narrower than it reads: the agent reports nothing until it reads a list (`tunnel.rs:233`, `wait_for(Option::is_some)`), so the broker keeps granting by the last report it took, and it serves no service then, so a session of the first protocol carries nothing and ends once `hybrid` is read again.
- **Plain sessions** have no tunnel layer and are served before the tunnel's encryption is looked at (`server.rs:141`), as they should be; but the pages say a tunnel set to `hybrid` takes no session without it: [finding 2](#2-the-handbook-says-a-tunnel-set-to-hybrid-takes-no-session-without-it-a-plain-session-to-a-service-with-plain-access-has-no-encryption-at-all).

**The broker's one change.** `crates/zae-tunnel-broker/src/sessions.rs:611` gained `Protocol::NoiseIkHfs` beside `Protocol::NoiseIk` in `offered`, though the spec says the broker does not change (decision 10). Its behaviour did not: the grant crate's `Protocol` learned the name, so the match had to name the new variant, and the arm it would otherwise fall to, `Unknown`, takes the same name too (44 printable characters, under the limit of 255), as a broker of 0.1.0 does. The broker's test `the_second_encryption_protocol_is_matched_and_kept_by_its_name` holds that. Not a finding.

## The advisories, and the versions

`cargo-audit audit --deny warnings` at `3ef1ba9`, with the database of 2026-12-10, scanned 385 crates and found nothing beyond what `.cargo/audit.toml` accepts. RustSec has two advisories for `snow`, RUSTSEC-2024-0011 and RUSTSEC-2026-0626, both fixed by 0.10.3, as the first review said, and none for `ml-kem`, `kem` or `module-lattice`. `Cargo.lock` holds `snow` 0.10.3 (checksum `9cdc2f45…c42f`, the one the research note measured with) and no other version, and `ml-kem` 0.3.7; `scripts/repository.test.mjs` holds the pin of `snow`. The crates beneath them are `chacha20poly1305` 0.11.0, `curve25519-dalek` 5.1.0 (which RUSTSEC-2026-0620, of its AVX-512 backend, spares from 5.1.0) and `sha2` 0.11.3.

## Size

The npm package ships the core's WebAssembly as `dist/core.wasm`, copied from `cargo build --release --locked --package zae-tunnel-wasm --target wasm32-unknown-unknown` (`packages/zae-tunnel/build-wasm.mjs`), with no other step. Each was built so from a checkout of its commit with Rust 1.99.0, and gzipped with GNU gzip 1.12:

| The core's browser build                                  | Commit    | Raw bytes | `gzip -9` | `gzip -6` |
| --------------------------------------------------------- | --------- | --------: | --------: | --------: |
| One protocol: the first parent of #315's merge, with #314 | `4eb36ab` | 1,289,241 |   376,965 |   378,231 |
| Both protocols: #315's merge                              | `10a8238` | 1,353,235 |   396,996 |         – |
| Both protocols, with #316 to #319                         | `3ef1ba9` | 1,366,925 |   400,059 |   401,613 |

The second protocol adds 63,994 bytes (5.0 %), 20,031 gzipped (5.3 %); with what #316 to #319 added to the bindings, the build at `3ef1ba9` is 77,684 bytes (6.0 %) and 23,094 gzipped (6.1 %) larger than before #315. The prototype's small client grew by 37,078 bytes, 12,786 gzipped (ADR-0003-001, consequences); the core's growth is larger because it holds `ml-kem` with `alloc`, which caches the expanded matrix, and the agent's role. Not a finding.

## Time

What is timed is a handshake between two cores joined in memory, as the core's `two_cores` tests join them: from the grant handed to the client's core to both cores saying the channel is open. That is both ends' handshake, the agent's reading of the first message with each protocol it accepts in turn, its check of the grant's ES256 signature, and the session layer's own messages; making the cores and signing the grant are not in it. Both ends run on one thread, so a real client pays its own share alone. The harness is given in full under [The harness](#the-harness), so that it can be run again.

Natively: release build, Rust 1.99.0, one core of an NVIDIA GB10's Arm Cortex-X925, 2,000 handshakes of each after 100 to warm up.

| Native                                                        | Median |   Mean | 90th percentile |
| ------------------------------------------------------------- | -----: | -----: | --------------: |
| The first protocol, from an agent that lists it first         | 544 µs | 544 µs |          547 µs |
| The second protocol, from an agent that lists it first        | 586 µs | 586 µs |          589 µs |
| The second protocol, from an agent that lists the first first | 638 µs | 638 µs |          641 µs |
| The first protocol, from an agent that lists the second first | 597 µs | 597 µs |          600 µs |

In a browser: the same harness built for `wasm32-unknown-unknown`, in headless Chromium 159.0.8154.6 (Playwright's) on the same machine, 500 of each after 50; and in Node 26.14.0 for comparison. A page's `performance.now()` is coarsened to 100 µs, so the browser's medians are steps of it and its means are the numbers to read.

| WebAssembly, mean                                             | Chromium |     Node |
| ------------------------------------------------------------- | -------: | -------: |
| The first protocol, from an agent that lists it first         | 1,244 µs | 1,223 µs |
| The second protocol, from an agent that lists it first        | 1,381 µs | 1,365 µs |
| The second protocol, from an agent that lists the first first | 1,493 µs | 1,474 µs |
| The first protocol, from an agent that lists the second first | 1,350 µs | 1,320 µs |

So the second protocol costs 42 µs (7.7 %) more than the first natively and about 140 µs (11 %) more in WebAssembly, between two ends of a release that lists it first; well under a millisecond either way, against the round trips through AWS's session service that open a session. Once the order changes, a client older than 0.2.0 costs an agent one X25519 more, the read of its message with the second protocol first: 53 µs natively. Not a finding.

## The handbook's claims, checked

Each claim below is a sentence of the handbook at `3ef1ba9` that says what the hybrid key exchange, or the requirement, does. A claim found false is a finding.

| Page and claim                                                                                                                                                                 | What the code says                                                                                                                                                                       | Holds                                                                                                                                                                                               |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Architecture and home: in a session with a hybrid key exchange, what the tunnel carries stays unreadable to someone who records it and later breaks X25519, while ML-KEM holds | The transport's keys are split after `ekem1` and `se`, so they rest on the ML-KEM secret too; `readers.rs` shows a reader with every X25519 result opens nothing after the first message | Yes                                                                                                                                                                                                 |
| Architecture: a session with `Noise_IK_25519_ChaChaPoly_SHA256` has no more than X25519 against a recorder                                                                     | `readers.rs` reads all of one with every X25519 result                                                                                                                                   | Yes                                                                                                                                                                                                 |
| Architecture: a recorder who later breaks X25519 still reads a hybrid session's first message, the client's key and the grant                                                  | The first message's `s` and payload are encrypted under `es` and `ss` alone (`IKhfs`: `e, es, e1, s, ss`); `readers.rs` opens them                                                       | Yes                                                                                                                                                                                                 |
| Architecture: who is let in rests on today's algorithms: the keys are X25519, the grant's signature ES256                                                                      | `PublicKey` is X25519; `Keys::verify` takes ES256 alone                                                                                                                                  | Yes                                                                                                                                                                                                 |
| Architecture: both protocols add no round trip, and the grant is in the first message                                                                                          | `-> e, es, e1, s, ss` and `<- e, ee, ekem1, se` (`noise.rs:64-75`)                                                                                                                       | Yes                                                                                                                                                                                                 |
| Architecture: the grant names the protocol, and both ends refuse a grant for one they do not speak; a client offers both                                                       | `usable` (`tunnel.rs:1267`); `Handshake::agent` and `admit`; the client offers `PROTOCOLS` (`crates/zae-tunnel-client/src/session.rs:305`)                                               | Yes                                                                                                                                                                                                 |
| Architecture: the broker takes the first of the agent's list that the client offers                                                                                            | `sessions.rs:110-114`                                                                                                                                                                    | Yes                                                                                                                                                                                                 |
| Architecture and command line: a tunnel set to `hybrid` reports and accepts the second protocol alone; the broker cannot lower it                                              | `Encryption::protocols`; `server.rs:222`, `:285`; the joined tests                                                                                                                       | Yes                                                                                                                                                                                                 |
| Command line and glossary: a person at the device can require the hybrid key exchange "of every session to it"; a tunnel set to it "takes no session without it"               | A plain session to a service with plain access is served with no encryption at all (`server.rs:141`)                                                                                     | No ([2](#2-the-handbook-says-a-tunnel-set-to-hybrid-takes-no-session-without-it-a-plain-session-to-a-service-with-plain-access-has-no-encryption-at-all))                                           |
| Command line: the agent takes a change up within seconds, and the tunnel's sessions without the hybrid key exchange end                                                        | A look every 2 s; `Input::Protocols` ends them with `NotAccepted`; `setting_hybrid_ends_an_open_session_of_the_first_protocol_and_keeps_one_of_the_second`                               | Yes                                                                                                                                                                                                 |
| Command line: a client older than 0.2.0 is refused by the broker with `protocol_unsupported`                                                                                   | `sessions.rs:112-114`                                                                                                                                                                    | Yes                                                                                                                                                                                                 |
| Command line: a list that cannot be read is not written over, and the agent serves as the last one it could read said, its setting too                                         | So once one was read; before that, as `any` with no services                                                                                                                             | As worded ([1](#1-a-tunnel-set-to-hybrid-takes-a-session-of-either-protocol-where-its-list-cannot-be-read-as-the-agent-starts-and-a-program-older-than-020-that-writes-the-list-drops-the-setting)) |
| Command line, client and the libraries: a client says which encryption protocol each session uses                                                                              | The client reads it from the grant its core built the handshake for (`zt_encryption`, `Encryption`)                                                                                      | Yes                                                                                                                                                                                                 |
| Architecture: `snow` had a security review by Trail of Bits, reported in March 2024, of one commit (`009411d`), which does not say whether `hfs` was in scope                  | So; that commit has the feature `hfs`, is of 0.9.0 and is 91 commits before `v0.10.3`, whose crate README says "has not received any formal audit"                                       | As worded ([4](#4-the-architecture-pages-sentence-on-snows-audit-holds-only-as-worded-the-reviewed-commit-is-91-commits-before-0103-whose-own-readme-says-it-has-had-no-formal-audit))              |
| Architecture: `ml-kem`'s own README says that it has never been independently audited                                                                                          | "The implementation contained in this crate has never been independently audited!" (0.3.7)                                                                                               | Yes                                                                                                                                                                                                 |
| Architecture: each agent lists the first protocol first, so a session has the hybrid key exchange only where its tunnel requires it                                            | `PROTOCOLS` at `3ef1ba9` (`tunnel.rs:125`); this ticket changes both                                                                                                                     | Yes, until this ticket                                                                                                                                                                              |

## The order change

The same pull request makes an agent list the second protocol first (spec #310, decision 20): `PROTOCOLS` in `crates/zae-tunnel-core/src/tunnel.rs` is `[NoiseIkHfs, NoiseIk]`, which an agent reports for a tunnel nobody set and a client offers. A tunnel set to `hybrid` still reports the second alone. The broker, which takes the first of the agent's list that the client offers, then gives a session between a client and an agent of this release the second protocol with nothing set, and a client older than 0.2.0, which offers the first alone, the first. The architecture page and the command-line page say so, and the Rust example's short subset, which every merge to `main` and the workflow "The examples" run against the test deployment, fails unless its session has the hybrid key exchange.

## Findings

### 1. A tunnel set to `hybrid` takes a session of either protocol where its list cannot be read as the agent starts, and a program older than 0.2.0 that writes the list drops the setting

- **Breaks:** spec #310, decision 12, "a tunnel set to `hybrid` reports the second protocol alone, and its agent's core accepts no other"; `docs/command-line.md:264`, the agent "serves as the last one it could read said, its setting too".
- **Where:** `OwnList::served` (`crates/zae-tunnel-agent/src/services.rs:306-311`) gives the last list that could be read, which before any could is `Kept::default()`: no services and `Encryption::Any`. The agent gives each session's core `list.encryption()` from it (`agent.rs:486`, `server.rs:222`). And `Kept` (`services.rs:84-97`) takes fields it does not know, so a release before 0.2.0 that reads the list and writes it back, as `zae-tunnel service` and its agent's take of a change from elsewhere do, drops `encryption`.
- **What an attacker or a mistake gets:** at an agent's start with a list it cannot read, a session of the first protocol, which reaches no service and ends once the list is read; the agent reports nothing meanwhile, so the broker grants as before. After a device goes back to an older release and forward again, a tunnel that takes either protocol, where its person set `hybrid`, with nothing said.
- **Before the order changes:** no. Neither path is touched by the order, and the first carries nothing.

Proposed issue:

> **Title:** A tunnel set to hybrid takes a session of either protocol where its list cannot be read as the agent starts, and a program older than 0.2.0 that writes the list drops the setting
>
> What a tunnel requires of its sessions' encryption is kept in its `services.json` (`Kept`, `crates/zae-tunnel-agent/src/services.rs`), and read through `OwnList::served`, which gives the last list that could be read. Before any could, that is `Kept::default()`: no services, and `Encryption::Any`. So an agent that starts while the list cannot be read gives each session's core both encryption protocols, where the device had set `hybrid`; it reports nothing until a list is read and serves no service, so such a session carries nothing, and the agent ends it once it reads `hybrid` again. Separately, `Kept` takes fields it does not know, so a `zae-tunnel` older than 0.2.0 that changes the tunnel's services on the device, or its agent taking a change from elsewhere, writes the list back without `encryption`. Have an agent that has read no list yet take its tunnel as `hybrid`, keep the setting where a release before 0.2.0 does not rewrite it or say in the page that going back to one drops it, and test both in `crates/zae-tunnel-agent/tests/encryption.rs`. From the security review, finding 1. Not needed before the order changes.
>
> Issue: #324

### 2. The handbook says a tunnel set to `hybrid` takes no session without it; a plain session to a service with plain access has no encryption at all

- **Breaks:** `GLOSSARY.md:102`, a tunnel set to `hybrid` "takes no session without it"; `docs/command-line.md:251`, "require the **hybrid key exchange** of every session to it"; the agent's line "requires the hybrid key exchange of every session".
- **Where:** `Server::serve` (`crates/zae-tunnel-agent/src/server.rs:141-143`) serves a plain session to a service with plain access before the tunnel's encryption is looked at. That is plain access as documented (`docs/command-line.md`, "Plain access"); the sentences that say otherwise are the defect. Spec #310 leaves plain sessions unchanged (Out of Scope).
- **What an attacker or a mistake gets:** a person who sets `hybrid` on a tunnel with plain access on for a service may believe every session to it is out of a recorder's reach, while AWS's session service can read and alter what a plain session carries to that service.
- **Before the order changes:** no; the order does not touch it. The pages and the command's words before 0.2.0 is released.

Proposed issue:

> **Title:** The handbook says a tunnel set to hybrid takes no session without it, but a plain session to a service with plain access has no encryption at all
>
> `GLOSSARY.md` says a tunnel set to `hybrid` "takes no session without it", `docs/command-line.md` that a person at the device can require it "of every session to it", and so does the agent's line for it. `Server::serve` (`crates/zae-tunnel-agent/src/server.rs`) serves a plain session to a service with plain access before it looks at the tunnel's encryption, as it should. Say in each place that the requirement is of sessions with the tunnel layer, and that a plain session has no encryption whatever the tunnel requires; have `zae-tunnel set --encryption hybrid` say so where a service of the tunnel has plain access. From the security review, finding 2. Not needed before the order changes; the pages before 0.2.0 is released.
>
> Issue: #325

### 3. The core leaves a handshake's drawn bytes, and the ML-KEM seed, randomness and shared secrets it copies, in memory after use

- **Breaks:** nothing written; the brief asked whether the pool clears what it handed out, and whether the copies on the stack are cleared. Neither is.
- **Where:** `Drawn` (`crates/zae-tunnel-core/src/tunnel/noise.rs:122-175`) keeps every byte it hands out and frees its `Vec` with the handshake, unchanged; `MlKem::generate`, `encapsulate` and `decapsulate` (`noise.rs:234-271`) leave the 64-byte seed, the 32 bytes of randomness and the 32-byte shared secret on the stack. The pool holds, until the handshake completes, the client's ephemeral X25519 key and ML-KEM seed, or the agent's ephemeral key and the encapsulation's randomness, from which its shared secret follows. `snow` 0.10.3 clears nothing of its own.
- **What an attacker or a mistake gets:** someone who can later read the process's memory, or a dump or swap of it, may recover a recent session's ephemeral secrets, and with a recording read it. The hybrid key exchange's promise is against a recorder, who cannot read memory.
- **Before the order changes:** no. The first release's review left the X25519 keys so, and `snow`'s own copies stay whatever the core does.

Proposed issue:

> **Title:** The core leaves a handshake's drawn bytes, and the ML-KEM seed, randomness and shared secrets it copies, in memory after use
>
> `Drawn` (`crates/zae-tunnel-core/src/tunnel/noise.rs`) hands out a handshake's randomness in order without clearing it, and frees it uncleared; `MlKem` leaves the seed, the randomness and the shared secret on the stack. `ml-kem`'s `zeroize` clears the decapsulation key on drop; `snow` 0.10.3 clears nothing. Clear what `Drawn` hands out as it hands it out, and the rest on drop, with `zeroize`; wrap the seed, randomness and shared secrets in `Zeroizing`. From the security review, finding 3. Not needed before the order changes.
>
> Issue: #326

### 4. The architecture page's sentence on `snow`'s audit holds only as worded: the reviewed commit is 91 commits before 0.10.3, whose own README says it has had no formal audit

- **Breaks:** nothing false; spec #310, decision 22 asks the page to say which libraries the encryption rests on and which has been audited, so that a reader can judge (user story 23).
- **Where:** `docs/architecture.md:81`. `009411d` is of 2023-08-23 and its `Cargo.toml` says 0.9.0 and has `hfs`. GitHub's comparison of `009411d...v0.10.3` is 91 commits that change `src/handshakestate.rs`, `src/builder.rs`, `src/params/` and the resolvers, the fix of RUSTSEC-2026-0626 among them. The README in the crate of 0.10.3 says "This library has not received any formal audit"; the maintainer cited the review and removed that line later, on `main` (`09d3baf`, "Add Trail of Bits security audit and remove security disclaimer").
- **What an attacker or a mistake gets:** a reader may take the version we ship for the reviewed one, or find the crate's own README saying the opposite of the page.
- **Before the order changes:** no.

Proposed issue:

> **Title:** The architecture page's sentence on snow's audit holds only as worded: the reviewed commit is 91 commits before 0.10.3, whose own README says it has had no formal audit
>
> `docs/architecture.md` ("What has been audited") says `snow` had a review by Trail of Bits of one commit, `009411d`. That commit is of 0.9.0, 91 commits before `v0.10.3`, which change the handshake's state, and the README published with 0.10.3 still says the library "has not received any formal audit". Add that the reviewed commit is of 0.9.0, before the version the core takes, and that 0.10.3's own README predates the citation. From the security review, finding 4. Not needed before the order changes.
>
> Issue: #327

## Tests added

At the seams spec #310's Testing Decisions name. Each was shown red once by taking out the change it guards (the order of `PROTOCOLS`, the subset's check, the page's words), then green.

- `crates/zae-tunnel-agent/tests/report.rs`, `the_agent_reports_a_tunnels_key_and_protocols_once_as_its_node`, now expects the second protocol first in the report, and `crates/zae-tunnel-agent/tests/encryption.rs` the same of a tunnel set back to `any`; `tests/recordings/report.jsonl` was edited by hand to that order, as its README says.
- `crates/zae-tunnel/tests/joined/encryption.rs`, `with_nothing_set_a_client_of_this_release_gets_the_second_protocol_and_one_of_an_earlier_the_first`, and `setting_hybrid_ends_an_open_session_of_the_first_protocol_and_keeps_one_of_the_second`, whose session of the first protocol is now a client's that offers it alone.
- `examples/rust/src/subset.rs`, `a_subset_over_a_session_without_the_hybrid_key_exchange_did_not_pass`.
- `scripts/handbook.test.mjs`, "the architecture page says that a session between two ends of this release has the hybrid key exchange with nothing set, and an older end still gets the first protocol (#320)".

## The harness

Of what [Time](#time) measured. Put the three files in a folder outside the repository, set the path of `zae-tunnel-core` in `Cargo.toml` to the checkout's, and copy the checkout's `Cargo.lock` beside them so that `snow` and `ml-kem` are the versions it holds. `cargo run --release` times it natively. `cargo build --release --lib --target wasm32-unknown-unknown`, then `node page.mjs <the checkout>` times it in headless Chromium and in Node; it takes `playwright-core` from the npm package's `node_modules` (`pnpm install --frozen-lockfile --ignore-scripts`) and Chromium from Playwright's cache (`pnpm --filter @zeroae/zae-tunnel exec playwright-core install chromium-headless-shell`).

`Cargo.toml`:

```toml
[package]
name = "handshake-time"
version = "0.0.0"
edition = "2024"
publish = false

[lib]
crate-type = ["cdylib", "rlib"]

[dependencies]
zae-tunnel-core = { path = "<the checkout>/crates/zae-tunnel-core" }
bytes = "1"
data-encoding = { version = "2", default-features = false, features = ["alloc"] }
p256 = { version = "0.14", default-features = false, features = ["ecdsa"] }
serde_json = "1"
```

`src/lib.rs`:

```rust
//! A handshake of each encryption protocol between two cores joined in memory, as the
//! core's `two_cores` tests join them: the client's core is given a grant, and messages
//! move between the two until both say the channel is open. `protocol` is 0 for the first
//! encryption protocol and 1 for the second; `order` is 0 for an agent that lists the
//! first first, and 1 for one that lists the second first.

use std::collections::{BTreeMap, BTreeSet};

use data_encoding::BASE64URL_NOPAD;
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use serde_json::json;
use zae_tunnel_core::{
    UnixMillis,
    grant::{self, Grant, Keys, Protocol},
    session::Frame,
    tunnel::{Event, Input, Output, Role, SecretKey, Settings, Tunnel},
};

const START: u64 = 1_764_633_600_000;

type Random = Box<dyn FnMut(&mut [u8])>;

/// Not fit for anything but timing: a handshake costs the same whatever the bytes.
fn random(seed: u64) -> Random {
    let mut state = 0x2545_f491_4f6c_dd1d ^ seed;
    Box::new(move |bytes| {
        for byte in bytes {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *byte = state as u8;
        }
    })
}

fn time(millis: u64) -> UnixMillis {
    UnixMillis::new(millis).unwrap()
}

fn protocol(which: u32) -> Protocol {
    match which {
        0 => Protocol::NoiseIk,
        _ => Protocol::NoiseIkHfs,
    }
}

/// Two cores with a grant to give, and the client's.
pub struct Ends {
    client: Tunnel<Random>,
    agent: Tunnel<Random>,
    grant: String,
    open: [bool; 2],
}

impl Ends {
    pub fn new(which: u32, order: u32, seed: u64) -> Ends {
        let signing = SigningKey::from_slice(&[1; 32]).unwrap();
        let point = signing.verifying_key().to_sec1_point(false);
        let jwk = json!({
            "kty": "EC", "crv": "P-256", "kid": "key-1",
            "x": BASE64URL_NOPAD.encode(point.x().unwrap()),
            "y": BASE64URL_NOPAD.encode(point.y().unwrap()),
        });
        let keys = Keys::read(json!({ "keys": [jwk] }).to_string().as_bytes()).unwrap();
        let protocols = match order {
            0 => vec![Protocol::NoiseIk, Protocol::NoiseIkHfs],
            _ => vec![Protocol::NoiseIkHfs, Protocol::NoiseIk],
        };
        let agent = Role::Agent {
            version: "3.3.5828.0".into(),
            instance_id: "mi-0123".into(),
            session_id: "session-0123".into(),
            properties: BTreeMap::from([("portNumber".into(), "9101".into())]),
            tunnel: "tunnel-1".into(),
            key: SecretKey::new([9; 32]),
            grant_keys: keys,
            services: BTreeSet::from(["web".into()]),
            protocols,
        };
        let client = Role::Client {
            version: "1.2.896.0".into(),
        };
        let client = Tunnel::new(client, Settings::default(), random(2 * seed + 1));
        let agent = Tunnel::new(agent, Settings::default(), random(2 * seed + 2));
        let grant = Grant {
            tunnel: "tunnel-1".into(),
            service: "web".into(),
            owner: "owner-1".into(),
            client_key: client.client_key().unwrap(),
            protocol: protocol(which),
            expires: START / 1000 + 3600,
        };
        let input = grant.signing_input("key-1");
        let signature: Signature = signing.sign(input.as_bytes());
        let grant = grant::signed(&input, &signature.to_bytes().into());
        let mut ends = Ends {
            client,
            agent,
            grant,
            open: [false; 2],
        };
        let token = "token";
        ends.agent.handle(time(START), Input::Connected { token });
        ends.client.handle(time(START), Input::Connected { token });
        ends.run();
        ends
    }

    /// The handshake, from the grant to both ends open. Whether both are.
    pub fn handshake(&mut self) -> bool {
        let tunnel_key = SecretKey::new([9; 32]).public();
        let grant = self.grant.clone();
        let input = Input::Grant {
            grant: &grant,
            tunnel_key,
        };
        self.client.handle(time(START), input);
        self.run();
        self.open == [true, true]
    }

    /// Moves messages until neither core sends more.
    fn run(&mut self) {
        for _ in 0..10_000 {
            let from_client = drain(&mut self.client, &mut self.open[0]);
            let from_agent = drain(&mut self.agent, &mut self.open[1]);
            if from_client.is_empty() && from_agent.is_empty() {
                return;
            }
            for message in from_client {
                self.agent.handle(time(START), Input::Message(message));
            }
            for message in from_agent {
                self.client.handle(time(START), Input::Message(message));
            }
        }
        panic!("the cores never stop");
    }
}

fn drain(core: &mut Tunnel<Random>, open: &mut bool) -> Vec<bytes::Bytes> {
    let mut sent = Vec::new();
    loop {
        match core.poll(time(START)) {
            Output::Send(Frame::Binary(message)) => sent.push(message),
            Output::Send(Frame::Text(_)) => {}
            Output::Event(Event::Open { .. }) => *open = true,
            Output::Event(_) => {}
            Output::Wait(_) => return sent,
        }
    }
}

/// For a page: makes two cores, and times nothing; the page times `handshake`.
#[cfg(target_arch = "wasm32")]
mod page {
    use std::cell::RefCell;

    use super::Ends;

    thread_local! {
        static ENDS: RefCell<Option<Ends>> = const { RefCell::new(None) };
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn make(which: u32, order: u32, seed: u32) {
        let ends = Ends::new(which, order, seed.into());
        ENDS.with(|it| *it.borrow_mut() = Some(ends));
    }

    /// 1 where both ends are open.
    #[unsafe(no_mangle)]
    pub extern "C" fn handshake() -> u32 {
        ENDS.with(|it| it.borrow_mut().as_mut().unwrap().handshake()).into()
    }
}
```

`src/main.rs`:

```rust
use std::time::{Duration, Instant};

use handshake_time::Ends;

const WARM: usize = 100;
const TIMES: usize = 2000;

fn main() {
    let cases = [
        ("first protocol, agent lists the first first", 0, 0),
        ("second protocol, agent lists the first first", 1, 0),
        ("second protocol, agent lists the second first", 1, 1),
        ("first protocol, agent lists the second first", 0, 1),
    ];
    for (name, which, order) in cases {
        let mut took = Vec::with_capacity(TIMES);
        for n in 0..WARM + TIMES {
            let mut ends = Ends::new(which, order, n as u64);
            let began = Instant::now();
            assert!(ends.handshake(), "{name}");
            if n >= WARM {
                took.push(began.elapsed());
            }
        }
        took.sort();
        let mean = took.iter().sum::<Duration>() / TIMES as u32;
        let micros = |it: Duration| it.as_secs_f64() * 1e6;
        println!(
            "{name}: median {:.1} µs, mean {:.1} µs, p90 {:.1} µs, of {TIMES}",
            micros(took[TIMES / 2]),
            micros(mean),
            micros(took[TIMES * 9 / 10]),
        );
    }
}
```

`page.mjs`:

```js
import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { join } from "node:path";

const checkout = process.argv[2];
const require = createRequire(
  join(checkout, "packages/zae-tunnel/package.json"),
);
const { chromium } = require("playwright-core");
const wasm = readFileSync(
  new URL(
    "target/wasm32-unknown-unknown/release/handshake_time.wasm",
    import.meta.url,
  ),
);

/** Runs in the page, and in Node. */
async function time(bytes) {
  const { instance } = await WebAssembly.instantiate(bytes, {});
  const { make, handshake } = instance.exports;
  const cases = [
    ["first protocol, agent lists the first first", 0, 0],
    ["second protocol, agent lists the first first", 1, 0],
    ["second protocol, agent lists the second first", 1, 1],
    ["first protocol, agent lists the second first", 0, 1],
  ];
  const [warm, times] = [50, 500];
  const lines = [];
  for (const [name, which, order] of cases) {
    const took = [];
    for (let n = 0; n < warm + times; n += 1) {
      make(which, order, n);
      const began = performance.now();
      if (handshake() !== 1) throw new Error(`${name}: not open`);
      if (n >= warm) took.push(performance.now() - began);
    }
    took.sort((a, b) => a - b);
    const mean = took.reduce((a, b) => a + b, 0) / times;
    const us = (ms) => (ms * 1000).toFixed(0);
    lines.push(
      `${name}: median ${us(took[times / 2])} µs, mean ${us(mean)} µs, p90 ${us(took[(times * 9) / 10])} µs, of ${times}`,
    );
  }
  return lines;
}

const server = createServer((request, response) => {
  if (request.url === "/handshake_time.wasm") {
    response.writeHead(200, { "content-type": "application/wasm" });
    return response.end(wasm);
  }
  response.writeHead(200, { "content-type": "text/html" });
  response.end("<!doctype html><title>handshake</title>");
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const origin = `http://127.0.0.1:${server.address().port}`;
const browser = await chromium.launch();
try {
  const page = await browser.newPage();
  await page.goto(origin);
  console.log(`Chromium ${browser.version()}`);
  const lines = await page.evaluate(
    async ({ source, origin }) => {
      const time = new Function(`return (${source})`)();
      const bytes = await (
        await fetch(`${origin}/handshake_time.wasm`)
      ).arrayBuffer();
      return time(bytes);
    },
    { source: time.toString(), origin },
  );
  for (const line of lines) console.log(`browser: ${line}`);
} finally {
  await browser.close();
  server.close();
}
for (const line of await time(wasm))
  console.log(`node ${process.version}: ${line}`);
```
