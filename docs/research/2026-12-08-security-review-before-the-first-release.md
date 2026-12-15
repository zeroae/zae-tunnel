# The security review before the first release (issue #92)

Read on 2026-12-07 and 2026-12-08, at the commit `8dd8f2a` of `main`, which is the tip of `e1/51-release`. It is a reading of the code against what spec #51 decides, against ADR-0001-002, ADR 0003, ADR-0001-004 and ADR 0005, and against what the handbook promises, with the tests it adds and the advisories of RustSec. Nothing in it was run against AWS. The owner reads it before pushing the first tag; each finding below is filed as an issue labelled `security` and `origin:review`, and says whether it must be fixed before a release.

## Answer

The encryption holds as ADR 0003 says. The client's core makes its key and the handshake's from the randomness its binding gives it once; the grant goes in the first message of `Noise_IK_25519_ChaChaPoly_SHA256`, and the agent's core lets in only a client whose grant one of the broker's keys signed, for this tunnel, naming the key that the handshake proved, unexpired by the core's clock, for a protocol it speaks, and only once the client has shown that it holds that key. `snow` 0.10.3 has both of its advisories fixed. The agent serves only `Port` sessions, and the broker answers only the owner of a tunnel.

Eleven findings, five of them to be fixed before a release:

| #   | Finding                                                                                            | Before a release | Issue |
| --- | -------------------------------------------------------------------------------------------------- | ---------------- | ----- |
| 1   | `PageSignIn` takes an access token without checking its audience                                   | Yes              | #236  |
| 2   | `serde_json` 1.0.154 has two advisories, and the broker parses what a caller sends as a `Value`    | Yes              | #237  |
| 3   | The trust page says the agent never has a person's sign-in; it has one for saved listeners         | Yes (the page)   | #238  |
| 4   | The trust page says a stolen session address and token are of no use; not while plain access is on | Yes (the page)   | #239  |
| 5   | The handbook says the broker is not told of plain access; a device's answer tells it               | Yes (the page)   | #240  |
| 6   | A pull request runs no check of advisories                                                         | No               | #241  |
| 7   | The npm binding reads `crypto.getRandomValues` and `Date.now` from the global object at each call  | No               | #242  |
| 8   | The native and WebAssembly bindings turn a time of zero, or before 1970, into one millisecond      | No               | #243  |
| 9   | On Windows, a folder that `ZAE_TUNNEL_CONFIG_DIR` names is not made its user's alone               | No               | #244  |
| 10  | Two claims of the trust page hold only as worded: the broker's role alone, and a copied key        | No               | #245  |
| 11  | `snow`'s requirement, `0.10`, admits the versions that RUSTSEC-2026-0626 affects                   | No               | #246  |

## How it was read

- Ticket #92 and spec #51, its Problem Statement, Solution, and the sections "Encryption", "Access and the broker", "The agent" and "The clients"; ADR-0001-002, ADR 0003, ADR-0001-004 and ADR 0005.
- The handbook's pages that state what is promised, as claims: `docs/architecture.md` (the trust page), `docs/command-line.md`, `docs/operate.md` and `docs/reference/config.md`.
- The code of every control that `scripts/ci/security-paths.sh list` names (access decisions, grants, sign-in, plain access, node credentials, IAM), and the bindings' randomness and clock: `crates/zae-tunnel-native/src/driver.rs` (the Rust client, the agent and the Python package), `crates/zae-tunnel-wasm/src/lib.rs` with `packages/zae-tunnel/src/core.ts` (Node and the browser), and `crates/zae-tunnel-python`.
- `cargo audit` 0.23.0 against `Cargo.lock`, with the RustSec advisory database at its commit `b5747e8` of 2026-12-07, which loaded 1,627 advisories.

## The review is a document in the repository

It is this note. It is in `docs/research/` because that is where the repository keeps a dated reading of sources that the code is checked against, and because the handbook's build leaves `docs/research/` off the site (`mkdocs.yml`, `exclude_docs`), as a review of unreleased code should be.

## `snow`

**The pinned version.** `crates/zae-tunnel-core/Cargo.toml:18` asks for `snow = "0.10"` with only `use-chacha20poly1305`, `use-curve25519` and `use-sha2`, and without `use-getrandom`, so `snow` has no randomness of its own. `Cargo.lock:2816` pins 0.10.3 (checksum `9cdc2f45…c42f`), over `chacha20poly1305` 0.11.0, `curve25519-dalek` 5.1.0 and `sha2` 0.11.3.

**Its advisories.** RustSec has two for `snow`, and 0.10.3 has the fix of both:

- RUSTSEC-2024-0011 (CVE-2024-58265): a payload that failed to decrypt still moved the nonce of a stateful `TransportState`, so whoever can inject into the channel could stop delivery. Fixed in 0.9.5.
- RUSTSEC-2026-0626 (GHSA-hxgq-9wwm-g797), of 2026-11-30: a handshake that failed to read a message did not roll back its cipher state. Fixed in 0.10.2 and 0.9.7. The core would not have been open to it in any case: any handshake message that fails to read ends the channel (`crates/zae-tunnel-core/src/tunnel.rs:1064-1077`), so it never reads a second one after a failure.

`snow` has still had no formal audit; nothing found here replaces one. `cargo audit` found nothing else in the crypto crates: `p256` 0.14.0 and `ecdsa` 0.17.0 (the grant's ES256), `ring` 0.17.14 (the node key's RSA-PSS signatures, and TLS), `rsa` 0.10.0 (only to make the node key and write it, not to sign, so RUSTSEC-2023-0071's timing of private-key operations does not reach it). It found two advisories in `serde_json` ([finding 2](#2-serde_json-10154-has-two-advisories-and-the-broker-parses-what-a-caller-sends-as-a-value)) and that `chrono`, which `oauth2` and the agent use, is unmaintained (RUSTSEC-2026-0543, a warning).

**How the Noise pattern, the grant and the client's key are bound, as ADR 0003 says.**

1. The pattern is one constant, `Noise_IK_25519_ChaChaPoly_SHA256` (`crates/zae-tunnel-core/src/tunnel/noise.rs:16`), and the grant names it (`crates/zae-tunnel-grant/src/lib.rs:39-47`). A client sends nothing on a grant for a protocol it does not speak (`tunnel.rs:1239-1241`, `usable`), and the agent refuses one with `protocol unsupported` (`crates/zae-tunnel-core/src/tunnel/agent.rs:78-80`). The broker picks the protocol from what the agent reported and the client offered (`crates/zae-tunnel-broker/src/sessions.rs:107-112`), and signs it, so nobody between can choose it.
2. The client's handshake is built with the tunnel's public key as the responder's static key (`noise.rs:108-114`), so only the holder of the tunnel's private key can read its first message or write the answer.
3. The grant is the payload of the first message (`tunnel.rs:1036-1058`), encrypted under the `es` and `ss` keys of IK, so only the tunnel can read it.
4. The agent's core takes the client's static key from the handshake (`tunnel.rs:1130`, `handshake.peer()`), and admits the grant only where its `cnf` names that key: anything else is `Stranger::AnotherKey`, closed with no word (`agent.rs:66-71`). Before that it checks that one of the broker's keys signed it, with ES256 alone and no `crit` (`crates/zae-tunnel-grant/src/keys.rs:85-112`), and after it that it is for this tunnel (`agent.rs:72-74`).
5. A first message can be played again by whoever saw it, so it does not show that the client is there. The agent's core opens no stream until the client's first message of the channel decrypts under the keys of the completed handshake (`tunnel.rs:1083-1088`, `Phase::Confirming`), which only the holder of the client's private key and ephemeral key can make. The tests `a_first_message_that_is_played_again_is_not_admitted` and `a_client_that_was_admitted_shows_that_it_holds_the_key_before_the_agent_writes` (`crates/zae-tunnel-core/tests/tunnel.rs`) show it.
6. A further grant, inside the channel, is checked the same way, against the key the handshake proved (`tunnel.rs:831-847`), and the broker signs one only with the client key it recorded for the session, not one the caller sends (`sessions.rs:202-218`).

What the binding leaves, and is not a finding: the first message has the forward secrecy of IK's first message only, so whoever later has the tunnel's private key and a recording can read the grant in it, which names nothing secret; what the channel carries afterwards depends on `ee` and `se` too, and stays unreadable. The keys are not wiped from memory when they are dropped (`noise.rs:28-29`, `SecretKey` is `Clone` with no `Drop`), which matters only to whoever can read the process's memory.

## The random source in the Rust, Node, browser and Python bindings

The core takes a source of randomness once, at creation, as a function that fills bytes (`tunnel.rs:418-425`), and draws the session's key and the handshake's ephemeral key from it at once (`tunnel.rs:387-416`, `noise.rs:39-71`). `snow` is given those 32 bytes once and none after (`noise.rs:73-98`, `Once`): it has no source of its own, so nothing reaches it that the core did not draw.

| Binding                                                     | Where its randomness comes from                                                                                                                                                                                                        | Given once                                                            | Can an app's author supply it                                                                                                                                                                                                                                                                                                            |
| ----------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Rust (`zae-tunnel-client`, the command line, and the agent) | `getrandom::fill`, the operating system's (`crates/zae-tunnel-native/src/driver.rs:54-56`), which panics rather than give nothing. The agent's tunnel key and node key come from the same (`crates/zae-tunnel-agent/src/key.rs:37,89`) | Yes: `driver::session` passes it to `Tunnel::new` (`driver.rs:59-61`) | No. `Client::new` takes the broker's URL and a function for the access token (`crates/zae-tunnel-client/src/lib.rs:143`); `driver::of`, which takes a core, is `pub(crate)`                                                                                                                                                              |
| Python                                                      | The Rust client's, so the operating system's: the package wraps `zae-tunnel-client` (`crates/zae-tunnel-python/Cargo.toml`) and has no randomness of its own                                                                           | Yes, as the Rust client                                               | No: nothing of the package's surface takes randomness                                                                                                                                                                                                                                                                                    |
| Node and the browser                                        | `crypto.getRandomValues`, which the module imports as `zae.random` (`crates/zae-tunnel-wasm/src/lib.rs:46-63`, `packages/zae-tunnel/src/core.ts:76-89`)                                                                                | Yes: `Core::new` passes it to `Tunnel::new` (`lib.rs:140-148`)        | Not through the package's surface, which takes none. But the binding reads `crypto.getRandomValues` from the global object at each call, so whatever replaces it in the page or the process supplies the core's randomness ([finding 7](#7-the-npm-binding-reads-cryptogetrandomvalues-and-datenow-from-the-global-object-at-each-call)) |

The tests this review adds show that each binding gives every session a key of its own, which a source that gave nothing, or the same bytes, would not ([Tests added](#tests-added)).

## The clock in the same four

**The core.** One clock, Unix milliseconds, with every call. `UnixMillis::new(0)` is `None` (`crates/zae-tunnel-core/src/clock.rs:9-17`), so a time of zero cannot be passed at all; a step backwards is no time passed for timers, and the date waits for the clock to come back to where it was (`clock.rs:32-47`). The tests `a_time_of_zero_is_refused`, `a_step_backwards_is_no_time_passed` and `a_message_made_after_a_step_backwards_is_not_dated_before_the_step` (`crates/zae-tunnel-core/tests/session.rs`) show it.

**A grant's expiry.** The agent's core checks `exp` against the date (`agent.rs:75-77`, `ran_out` at `agent.rs:205-207`), so an expired grant is refused with `grant expired`, and a clock that steps back does not make it valid again: the tests `a_grant_that_expired_by_the_clock_the_core_was_passed_is_refused_with_its_reason` and `a_clock_that_steps_back_does_not_make_a_grant_valid_again` (`crates/zae-tunnel-core/tests/tunnel.rs`). A grant held through the session runs out by the time that has passed since it was taken (`agent.rs:94-104`), so a later step back of the date does not lengthen it either. The date is the device's: an agent whose clock is far behind takes a grant that has expired by everyone else's, from a client that holds the key it names. That is a limit of any check of an expiry by the end that checks it, and the grant's `cnf` still binds it to the one client.

| Binding                                   | Its time                                                     | A time of zero                                                                                                                                                                                                                  |
| ----------------------------------------- | ------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Rust, Python, the command line, the agent | `SystemTime::now()` since the Unix epoch (`driver.rs:46-51`) | Never passed: a clock before 1970 becomes 1 ms ([finding 8](#8-the-native-and-webassembly-bindings-turn-a-time-of-zero-or-before-1970-into-one-millisecond))                                                                    |
| Node and the browser                      | `Date.now()` (`core.ts:100`), passed with each call          | Never passed: `at` makes anything not finite, or under 1, into 1 ms (`crates/zae-tunnel-wasm/src/lib.rs:120-127`) ([finding 8](#8-the-native-and-webassembly-bindings-turn-a-time-of-zero-or-before-1970-into-one-millisecond)) |

So the core's refusal of zero is real, and no binding reaches it: each gives a time of 1 ms where its clock gives nothing usable. The test this review adds shows that the native driver gives the system's time ([Tests added](#tests-added)).

## What the agent enforces

- **Only `Port` sessions.** A session of any other type is turned away and closed, once, and answered each time AWS asks again (`crates/zae-tunnel-agent/src/tunnel.rs:416-431`, `turn_away` at `:497-525`); so is a `Port` session past the agent's limit of sessions. Tests: `every_kind_of_session_but_a_ports_is_closed_once_each_and_answered_each_time` and `a_ports_session_too_many_is_closed_once_and_answered_each_time` (`crates/zae-tunnel-agent/tests/run.rs`).
- **The grant.** As above, in [`snow`](#snow): the broker's signature, the tunnel, the client's key, the expiry, the protocol, and the proof that the client holds the key. A stream names its service, and the agent's core refuses it with `service not allowed` where the session holds no grant for it, `grant expired` where that has run out, and `service unknown` where the device has no such service (`agent.rs:184-196`); the driver looks again at the device's own list when it connects (`crates/zae-tunnel-agent/src/server.rs:448-458`). A grant that runs out holds its service's streams, and closes them a minute after the client is next heard (`agent.rs:125-178`). Tests in `crates/zae-tunnel-core/tests/streams.rs` and `grants.rs`.
- **The silent close.** A client the broker did not vouch for (a first message not for the tunnel, a grant that is not the broker's, of another key, or of another tunnel, a client that does not wait or does not confirm) ends the channel with `Error::Stranger`, which sends nothing (`crates/zae-tunnel-core/src/tunnel/error.rs:22-23`, `:54-68`); the driver logs it on the device and ends the session. A reason goes only, encrypted, to a client whose grant passed the signature, key and tunnel checks (`tunnel.rs:1122-1148`). Test: `a_stranger_gets_no_reason_though_its_grant_has_expired_and_is_for_another_protocol` (`crates/zae-tunnel-core/tests/tunnel.rs`).
- **Plain access.** A session whose document names a service that has plain access, and only one, may speak plain to that service's target (`server.rs:135-137`, `crates/zae-tunnel-agent/src/plain.rs`, `services.rs:254-282`); every other plain session is closed with no reason, and turning plain access off ends what it let in. It is set at the device alone: the broker refuses a change that names it (`crates/zae-tunnel-broker/src/lib.rs:805-811`) and so does the device (`crates/zae-tunnel-agent/src/asked.rs:31-34`). Tests in `crates/zae-tunnel/tests/joined/plain.rs` and `crates/zae-tunnel-agent/tests/asked.rs`. [Finding 4](#4-the-trust-page-says-a-stolen-session-address-and-token-are-of-no-use-not-while-plain-access-is-on) and [finding 5](#5-the-handbook-says-the-broker-is-not-told-of-plain-access-a-devices-answer-tells-it) are about what the pages say of it.

## What the broker enforces

- **The token check.** API Gateway's JWT authorizer takes only a token whose audience is one of the broker's own addresses and that carries one of their scopes (`packages/zae-tunnel-cdk/src/broker.ts:497-509`), on every route but the metadata document, the key set and the two an agent signs (`broker.ts:530-555`). The Lambda then takes the caller only from what API Gateway verified, and only an access token of the deployment's own app client (`crates/zae-tunnel-broker/src/caller.rs:30-46`). The two routes of an agent take only a signature as the node role, in a session named for a managed node of a registered device (`caller.rs:56-80`), and the node role may call those two routes and nothing else of the API (`broker.ts:292-299`).
- **The owner only.** Every table read of a tunnel or a session is keyed by the owner the token names (`crates/zae-tunnel-broker/src/tunnels.rs:200-221`, `sessions.rs:174-199`), so a caller reaches no tunnel or session of another's; a session starts only to a registered tunnel whose agent reported its key and has the service (`sessions.rs:96-106`). An agent's report is taken only from the node that registered the tunnel (`crates/zae-tunnel-broker/src/reports.rs:41-49`). Tests: `crates/zae-tunnel-broker/tests/sessions.rs`, `tunnels.rs` and `reports.rs`, against AWS's emulator.

## The key files on a device and the command line's refresh token

Every secret is written through `Draft` (`crates/zae-tunnel-native/src/files.rs`): a temporary file made in its folder and renamed into place, so nobody reads half of it. On Linux and macOS the temporary file is made with mode `0600` by `tempfile`, and the folder is made, or made again, with mode `0700` (`files.rs:54-67`), whatever `ZAE_TUNNEL_CONFIG_DIR` names. That holds for:

- `tunnels/<id>/registration.json`, the node's RSA key and the tunnel's X25519 key (`crates/zae-tunnel-agent/src/tunnels.rs:205-233`), whose keys come from the operating system's randomness (`key.rs:35-41`, `:86-90`), and which a removal deletes before its folder (`tunnels.rs:217-224`);
- `sign-in/<broker>.json`, the command line's refresh token (`crates/zae-tunnel-client/src/sign_in/store.rs:153-160`), which a sign-out first renames to a name of its own, so that what it reads is what it removes (`store.rs:86-120`);
- the registration code, which `create` takes on its standard input and never as an argument.

On Windows a new folder takes its permissions from the folder it is in (`files.rs:51-53`). Under the local profile folder, the default, those are the user's alone, beside the system's and the administrators'; under a folder that `ZAE_TUNNEL_CONFIG_DIR` names elsewhere they may not be ([finding 9](#9-on-windows-a-folder-that-zae_tunnel_config_dir-names-is-not-made-its-users-alone)). A recording of what crosses to AWS, which a variable for tests turns on, leaves every value out but the protocol's own words (`crates/zae-tunnel-agent/src/recording.rs`), with the test `no_secret_is_in_what_is_told_or_recorded`.

## Findings, filed, and which must be fixed before a release

Each is under [Findings](#findings), with its issue. Each is filed, labelled `security` and `origin:review`, as a sub-issue of #92: findings 1 to 11 are #236 to #246. Findings 1 to 5 must be fixed before a release; 6 to 11 need not be.

## The promise, and its limit

The promise: AWS's session service cannot read or alter what a tunnel carries. Every session with the tunnel layer is encrypted between our client and our agent, and no setting turns that off (`tunnel.rs:176-177`). The limit: the promise does not hold against a compromised broker. The broker gives the client the tunnel's public key and signs the grant for the client's key, so a broker that someone else controls could give a key of its own in place of either and sit in the middle. Nothing in the code closes that, as ADR 0003 decision 2 says, and the trust page says it where it states the promise. Two more limits stand beside it, as the trust page says: a plain session has no encryption, and the leg from the agent to the app is in plain.

## The handbook's claims, checked

Each claim below is a sentence of the handbook that says what is promised, with what the code says. A claim found false is a finding.

| Page and claim                                                                                                                                 | What the code says                                                                                                                                                                                       | Holds                                                                                                          |
| ---------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------- |
| Trust: every session a client opens is encrypted between the client and the agent; AWS cannot read or alter it                                 | `Tunnel` encrypts every stream with the Noise channel; the session layer carries only its messages (`tunnel.rs:1165-1214`). Test `two_cores_carry_bytes_that_the_session_layer_holds_only_as_ciphertext` | Yes                                                                                                            |
| Trust, step 1: the client's key is an X25519 key pair it keeps in memory alone                                                                 | `End::new` draws it (`tunnel.rs:391-401`); nothing writes it                                                                                                                                             | Yes                                                                                                            |
| Trust, step 2: API Gateway takes only a token for one of the broker's own addresses, before the Lambda runs                                    | `jwtAudience: addresses` (`broker.ts:504`)                                                                                                                                                               | Yes                                                                                                            |
| Trust, step 2: the Lambda checks the tunnel is the person's, has the service, and that its agent reported the key, and counts the start        | `sessions.rs:96-106`, `lib.rs:704-736`, `sessions.rs:257-275`                                                                                                                                            | Yes                                                                                                            |
| Trust, step 3: the grant is a JWT signed with ES256 by a KMS key, naming tunnel, service, owner, client key, protocol and expiry               | `grant_keys.rs:53-69`, `lib.rs:18-36` of the grant crate                                                                                                                                                 | Yes                                                                                                            |
| Trust, step 4: in the deployment's own permissions, the broker's role alone may start a session to a tunnel                                    | Of the roles the construct makes, only the broker's has `ssm:StartSession` (`broker.ts:351-364`); others in the account may have it                                                                      | As worded ([10](#10-two-claims-of-the-trust-page-hold-only-as-worded-the-brokers-role-alone-and-a-copied-key)) |
| Trust, step 5: the broker keeps and logs neither the session's address nor its token                                                           | Not in `SessionRecord` (`sessions.rs:117-127`); no log line names them                                                                                                                                   | Yes                                                                                                            |
| Trust, step 7: the agent checks signature, tunnel, client key, expiry and protocol, and tells a reason only to a client the broker vouched for | `agent.rs:66-84`, `tunnel.rs:1122-1148`                                                                                                                                                                  | Yes                                                                                                            |
| Trust, step 8: the agent opens no stream before the client confirms; it refuses a stream to a service with no grant or that the device lacks   | `tunnel.rs:1083-1088`, `agent.rs:184-196`                                                                                                                                                                | Yes                                                                                                            |
| Trust, table: the client holds its refresh token in a file only its user can read; in a page, the tab's `sessionStorage`                       | `store.rs:153-160`, `files.rs`; `sign-in.ts:101`. On Windows, see [9](#9-on-windows-a-folder-that-zae_tunnel_config_dir-names-is-not-made-its-users-alone)                                               | Yes                                                                                                            |
| Trust, table: the agent's node credentials may do no more than a managed node does, report to the broker and remove its own tunnel             | `broker.ts:274-300`, `lib.rs:857-868`                                                                                                                                                                    | Yes                                                                                                            |
| Trust, table: the agent never has a person's sign-in                                                                                           | The agent opens saved listeners with the sign-in of whoever signed in on the machine (`crates/zae-tunnel/src/agent/listening.rs`)                                                                        | No ([3](#3-the-trust-page-says-the-agent-never-has-a-persons-sign-in-it-has-one-for-saved-listeners))          |
| Trust, table: the app never learns who the person is; the agent passes nothing of the grant on                                                 | `server.rs:448-458` opens a plain TCP connection                                                                                                                                                         | Yes                                                                                                            |
| Trust: there is no switch to turn the encryption off                                                                                           | `Settings` has none (`tunnel.rs:176-203`)                                                                                                                                                                | Yes                                                                                                            |
| Trust: a session's address and token, stolen, are of no use                                                                                    | Not while a service has plain access: a session the broker starts names port 1, which leads to that service (`broker.ts:312-315`, `services.rs:370-400`)                                                 | No ([4](#4-the-trust-page-says-a-stolen-session-address-and-token-are-of-no-use-not-while-plain-access-is-on)) |
| Trust: a session anyone else in the account starts reaches nothing, unless plain access is on                                                  | `tunnel.rs` admits only a grant; `plain.rs`                                                                                                                                                              | Yes                                                                                                            |
| Trust and command line: plain access is off until a person at the device turns it on; the broker has no way to, and is not told of it          | No way to: `lib.rs:805-811`, `asked.rs:31-34`. Told: a device's answer to a change of a service with plain access says `plain_access` (`asked.rs:70-75`)                                                 | No ([5](#5-the-handbook-says-the-broker-is-not-told-of-plain-access-a-devices-answer-tells-it))                |
| Trust, operate and configuration: a copied key is not detected                                                                                 | Nobody is told of a copy; AWS refuses the old node key once the agent changes it (research note, fact 6)                                                                                                 | As worded ([10](#10-two-claims-of-the-trust-page-hold-only-as-worded-the-brokers-role-alone-and-a-copied-key)) |
| Trust and command line: any program on the machine can use a listener's port                                                                   | Listeners bind `127.0.0.1` with no check of the connecting program                                                                                                                                       | Yes                                                                                                            |
| Command line: `create` takes the code as no argument; it asks for it without showing it                                                        | `crates/zae-tunnel/src/main.rs`, `tunnel.rs`                                                                                                                                                             | Yes                                                                                                            |
| Command line: plain access is never set from elsewhere; `--plain-access` elsewhere is refused before the broker is asked                       | `crates/zae-tunnel/src/service.rs`; the broker refuses it too (`lib.rs:805-811`)                                                                                                                         | Yes                                                                                                            |
| Operate: the broker's role may start sessions only to the deployment's nodes, only with its document; end only the sessions it started         | `broker.ts:351-374`                                                                                                                                                                                      | Yes                                                                                                            |
| Operate: `PageSignIn` does what follows for a page, which includes checking that the token's `aud` is the broker's URL                         | `PageSignIn` checks no claim of the token (`packages/zae-tunnel/src/sign-in.ts:324-378`)                                                                                                                 | No ([1](#1-pagesignin-takes-an-access-token-without-checking-its-audience))                                    |
| Operate: a grant lives for `grantLife`; a removed person moves nothing for longer than that                                                    | `sessions.rs:208-217`; the agent closes a lapsed grant's streams a minute after the client is next heard                                                                                                 | Yes                                                                                                            |
| Configuration: everything is in one folder of the user's own, in files only that user can read                                                 | True on Linux and macOS, and on Windows in the default folder; not on Windows in a folder `ZAE_TUNNEL_CONFIG_DIR` names                                                                                  | No ([9](#9-on-windows-a-folder-that-zae_tunnel_config_dir-names-is-not-made-its-users-alone))                  |

## Tests added

At the seam the spec's Testing Decisions give the bindings: what a binding's core makes, through the binding's own surface. Each was shown red once by breaking the wiring it guards, then green with the code as it is.

**`crates/zae-tunnel-native/src/driver.rs`, `each_session_that_the_driver_makes_has_a_key_of_its_own`, and `the_time_that_the_driver_gives_a_core_is_the_systems`.** Red, with `random` filling nothing and `now` giving 1 ms:

```text
---- driver::tests::the_time_that_the_driver_gives_a_core_is_the_systems stdout ----
panicked at crates/zae-tunnel-native/src/driver.rs:769:9:
1796706124484 <= 1 <= 1796706124484
---- driver::tests::each_session_that_the_driver_makes_has_a_key_of_its_own stdout ----
assertion `left == right` failed
  left: 1
 right: 16
test result: FAILED. 0 passed; 2 failed; 0 ignored; 0 measured; 1 filtered out
```

Green, with the wiring restored (`cargo test -p zae-tunnel-native --features driver --lib driver::tests`):

```text
test driver::tests::the_time_that_the_driver_gives_a_core_is_the_systems ... ok
test driver::tests::each_session_that_the_driver_makes_has_a_key_of_its_own ... ok
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out
```

**`packages/zae-tunnel/test/core.test.mjs`, `each core that the binding makes has a key of its own`.** Red, with the built `zae.random` import passing its bytes through `(a) => a` in place of `crypto.getRandomValues`:

```text
✖ each core that the binding makes has a key of its own (13.772311ms)
  AssertionError [ERR_ASSERTION]: Expected values to be strictly equal:
  1 !== 16
ℹ pass 0
ℹ fail 1
```

Green, as built:

```text
✔ each core that the binding makes has a key of its own (14.266683ms)
ℹ pass 1
ℹ fail 0
```

The Python package's randomness and time are the native driver's, so the native tests stand for it.

What no test of the repository shows, and this review did once by hand for [finding 7](#7-the-npm-binding-reads-cryptogetrandomvalues-and-datenow-from-the-global-object-at-each-call): with the built package in Node 25.6.0, two cores made after `Object.getPrototypeOf(globalThis.crypto).getRandomValues = (bytes) => bytes.fill(7)` had the same key, `E75P6uryBMf9M1j8nAByGIHRdCeBKCJ-xnTzf3_pe20`, where two made before had keys of their own.

## Findings

### 1. `PageSignIn` takes an access token without checking its audience

- **Breaks:** ADR 0005 decision 1 ("takes a token of another audience, or of none, for no sign-in"); `docs/operate.md:111` ("`PageSignIn`, of the npm package, does what follows for a page … The page should check that it is").
- **Where:** `packages/zae-tunnel/src/sign-in.ts:324-378` (`#token`) checks the token's type and the scope the answer lists, and nothing of the token itself. The Rust client checks the issuer, signature, `token_use`, `client_id`, scope and `aud` (`crates/zae-tunnel-client/src/sign_in/server.rs:427-450`).
- **What an attacker or a mistake gets:** a page that a hostile broker's document points at another deployment's sign-in hands the hostile broker whatever token that sign-in gives. Today Cognito's `invalid_target` and API Gateway's audience check stop the token from working at the real broker, so the page's check is the second of three layers, and the one the ADR puts in the client is missing.
- **Before a release:** yes. It is the client's half of an accepted ADR, and the handbook says it is done.

Proposed issue:

> **Title:** PageSignIn takes an access token without checking its audience
>
> ADR 0005 decision 1 has the client take a token of another audience, or of none, for no sign-in, and `docs/operate.md` says `PageSignIn` checks that the token's `aud` is the broker's URL. `#token` in `packages/zae-tunnel/src/sign-in.ts` checks only `token_type` and the scope the answer lists. The Rust client checks `aud` (`crates/zae-tunnel-client/src/sign_in/server.rs`). Decode the access token's claims in `#token` and refuse, with `sign-in needed`, one whose `aud` is not the broker's URL (or a list holding it), whose `token_use` is not `access`, or whose `client_id` is not the document's; add the cases to `packages/zae-tunnel/test/sign-in.test.mjs`. From the security review, `docs/research/2026-12-08-security-review-before-the-first-release.md`, finding 1. Fix before a release.
>
> Issue: #236

### 2. `serde_json` 1.0.154 has two advisories, and the broker parses what a caller sends as a `Value`

- **Breaks:** no known advisory in what a release ships.
- **Where:** `Cargo.lock` pins `serde_json` 1.0.154. RUSTSEC-2026-0650 (2026-12-06): a `Value` parsed from untrusted text that holds `$serde_json::private::RawValue` escapes the depth limit and can overflow the stack; RUSTSEC-2026-0649: a `RawValue` deserialized from a `Map` skips validation. Both need `serde_json`'s `raw_value` feature, which `lambda_http` turns on in the broker. The broker parses every caller's body as a `Map<String, Value>` first (`crates/zae-tunnel-broker/src/lib.rs:933-942`), up to 4 KiB from any signed-in person and 32 KiB at `/report`.
- **What an attacker or a mistake gets:** a signed-in person, or anyone in the account who may invoke `/report`, may crash the broker's invocation with a crafted body. The agent and the clients are built today without `raw_value`, but a release built with `cargo build --workspace` unifies features, and the agent parses AWS's control messages as `Value` (`crates/zae-tunnel-core/src/control.rs:133-144`), where whoever can make a session document in the account chooses what it holds.
- **Before a release:** yes. The fix is a bump of the lock to 1.0.157 or later.

Proposed issue:

> **Title:** serde_json 1.0.154 has RUSTSEC-2026-0649 and RUSTSEC-2026-0650
>
> `cargo audit` fails on `Cargo.lock`: `serde_json` 1.0.154 has RUSTSEC-2026-0650 (a `Value` parsed from untrusted text can overflow the stack) and RUSTSEC-2026-0649 (`RawValue` from a `Map` skips validation), both fixed in 1.0.157. They need `raw_value`, which `lambda_http` turns on in the broker, and the broker parses every caller's body as `Map<String, Value>` (`crates/zae-tunnel-broker/src/lib.rs`, `body`). A workspace build would turn it on in the agent too, which parses AWS's control messages as `Value`. Update `serde_json` to 1.0.157 or later in `Cargo.lock`, and check that `cargo audit` passes. From the security review, `docs/research/2026-12-08-security-review-before-the-first-release.md`, finding 2. Fix before a release.
>
> Issue: #237

### 3. The trust page says the agent never has a person's sign-in; it has one for saved listeners

- **Breaks:** `docs/architecture.md:41`, the agent's row, "What it never has: A person's sign-in: a device needs none."
- **Where:** one agent serves both ends of a machine (ADR-0001-006, `docs/command-line.md`, "The agent of a machine"), and opens each saved listener's sessions with the sign-in of whoever signed in to its broker on the machine (`crates/zae-tunnel/src/agent/listening.rs`; `docs/operate.md:89`).
- **What an attacker or a mistake gets:** a reader who trusts the row may think that whoever takes over the agent's process, or its configuration folder, gets no person's access; on a machine with saved listeners they get a refresh token that reaches every tunnel of that person at that broker.
- **Before a release:** yes, the page: it is a promise the handbook makes and the code does not keep.

Proposed issue:

> **Title:** The trust page says the agent never has a person's sign-in, but it uses one for saved listeners
>
> `docs/architecture.md`, the table "Who holds what", says the agent never has a person's sign-in. The agent of a machine also opens its saved listeners with the sign-in of whoever is signed in to the tunnel's broker there (`crates/zae-tunnel/src/agent/listening.rs`; `docs/operate.md`, "How long a sign-in lasts"). Say that a device needs none for its own tunnels, and that on a machine with saved listeners the agent uses the refresh token in `sign-in/`, which reaches every tunnel of that person at that broker. From the security review, `docs/research/2026-12-08-security-review-before-the-first-release.md`, finding 3. Fix before a release.
>
> Issue: #238

### 4. The trust page says a stolen session address and token are of no use; not while plain access is on

- **Breaks:** `docs/architecture.md:46`, "A session's address and token, stolen, are of no use: the agent lets in only a client with a grant that names a key the client holds."
- **Where:** the deployment's session document names port 1 (`packages/zae-tunnel-cdk/src/broker.ts:312-315`), which the agent takes for the one service with plain access (`crates/zae-tunnel-agent/src/services.rs:370-400`), and serves either way (`crates/zae-tunnel-agent/src/server.rs:135-137`, `plain.rs:29-108`). The command-line page says so (`docs/command-line.md:236`).
- **What an attacker or a mistake gets:** on a device where exactly one service has plain access, whoever has the address and token of any session the broker started there, AWS included, reaches that service by speaking plain, with no grant.
- **Before a release:** yes, the page. The behaviour is plain access as documented; the sentence that says otherwise is the defect.

Proposed issue:

> **Title:** The trust page says a stolen session token is of no use, which is not so while a service has plain access
>
> `docs/architecture.md`, "What the encryption promises", says a session's address and token, stolen, are of no use. While one service of a device has plain access, a session that the broker starts to it names port 1 (`packages/zae-tunnel-cdk/src/broker.ts`), which the agent takes for that service (`crates/zae-tunnel-agent/src/services.rs`, `Named`), so whoever holds its address and token can speak plain and reach it with no grant. Add "unless a service of the device has plain access" to the sentence, and say the same in "Plain access". From the security review, `docs/research/2026-12-08-security-review-before-the-first-release.md`, finding 4. Fix before a release.
>
> Issue: #239

### 5. The handbook says the broker is not told of plain access; a device's answer tells it

- **Breaks:** `docs/architecture.md:65` and `docs/command-line.md:236`, "the broker has no way to, and is not told of it".
- **Where:** the device refuses a change from elsewhere to a service that has plain access with the reason `plain_access` and words that name it (`crates/zae-tunnel-agent/src/asked.rs:70-75`), and reports that answer to the broker, which keeps it for the owner to read (`crates/zae-tunnel-broker/src/lib.rs:839-855`). The command-line page lists that refusal.
- **What an attacker or a mistake gets:** the broker, and whoever reads its table, learns that a service has plain access when the owner asks to change it from elsewhere. Little, but the sentence is false.
- **Before a release:** yes, the pages.

Proposed issue:

> **Title:** The handbook says the broker is never told of plain access, but a device's answer to a change tells it
>
> `docs/architecture.md` ("Plain access") and `docs/command-line.md` ("Plain access") say the broker is not told of plain access. A device refuses a change from elsewhere of a service with plain access with the reason `plain_access` (`crates/zae-tunnel-agent/src/asked.rs`), and its report hands that answer to the broker. Say that the broker is told only that, in a device's answer to a change it handed on, or leave the answer's reason out of what goes to the broker. From the security review, `docs/research/2026-12-08-security-review-before-the-first-release.md`, finding 5. Fix before a release.
>
> Issue: #240

### 6. A pull request runs no check of advisories

- **Breaks:** spec #51 decision 27 asks the review to cover `snow`'s advisories; nothing keeps that true after it.
- **Where:** `.github/workflows/checks.yml` runs no `cargo audit` or `cargo deny`, and no `pnpm audit`. Finding 2 appeared on 2026-12-06 and nothing in the repository showed it.
- **What an attacker or a mistake gets:** an advisory in a crypto crate, or in a parser at the edge, ships unseen.
- **Before a release:** no, but before the open-source release.

Proposed issue:

> **Title:** Check RustSec's advisories on every pull request and before a release
>
> Nothing in `.github/workflows/` checks `Cargo.lock` against RustSec, so RUSTSEC-2026-0649 and -0650 in `serde_json` showed only in the security review. Add `cargo audit` (or `cargo deny check advisories`), with a pinned version, to the checks of a pull request and to the release, and say in `docs/develop.md` how an advisory that does not apply is accepted. From the security review, `docs/research/2026-12-08-security-review-before-the-first-release.md`, finding 6. Not needed before the first release.
>
> Issue: #241

### 7. The npm binding reads `crypto.getRandomValues` and `Date.now` from the global object at each call

- **Breaks:** spec #51 decision 13 and ADR-0001-004 decision 3, "an app's author never supplies it", and `crates/zae-tunnel-wasm/src/lib.rs:9-12` and `packages/zae-tunnel/src/core.ts:1-3`, which say the same.
- **Where:** `packages/zae-tunnel/src/core.ts:78-89` calls `crypto.getRandomValues` through the global object each time the module asks for bytes, and `core.ts:100` calls `Date.now`.
- **What an attacker or a mistake gets:** any script in the page or the process that replaces `getRandomValues` (a polyfill, a test helper left in, a compromised dependency) chooses the session's key and the handshake's ephemeral key, and AWS's service, which sees the handshake, can then read and alter the whole session. Shown by hand: two cores had the same key after the replacement ([Tests added](#tests-added)). A replaced `Date.now` chooses the clock. An app's author is trusted with what its page carries in plain, so the harm is the silent mistake, not the author.
- **Before a release:** no: the first release publishes the package only to GitHub Packages, privately. Before the open-source release.

Proposed issue:

> **Title:** The npm binding takes its randomness and time from globals that anything in the page can replace
>
> `packages/zae-tunnel/src/core.ts` calls `crypto.getRandomValues` and `Date.now` through the global object at each call, so whatever replaces them supplies the core's randomness and clock. With `getRandomValues` replaced by one that fills a constant, two cores made the same key. Take hold of `crypto.getRandomValues` (bound to its `crypto`) and `Date.now` once, when the module loads, before anything else of the package runs; in Node, take `webcrypto` from `node:crypto`; and refuse to make a core when the source gives bytes that are all the same. Test it in `packages/zae-tunnel/test/core.test.mjs`. From the security review, `docs/research/2026-12-08-security-review-before-the-first-release.md`, finding 7. Not needed before the first release.
>
> Issue: #242

### 8. The native and WebAssembly bindings turn a time of zero, or before 1970, into one millisecond

- **Breaks:** spec #51 decision 12 and ADR-0001-004 decision 2, "the core refuses a time of zero", which exists because a clock of zero dated messages 1970 and AWS closed the session.
- **Where:** `crates/zae-tunnel-native/src/driver.rs:46-51` turns a system clock before the epoch into 1 ms; `crates/zae-tunnel-wasm/src/lib.rs:120-127` turns anything not finite, or under 1, into 1 ms. Neither says so.
- **What an attacker or a mistake gets:** a machine whose clock is broken, or a page whose `Date.now` was replaced, gives the core 1970 silently, which the core's refusal was there to stop: a client's session fails as the prototype's did, and an agent takes any grant as unexpired, though a grant still names one client's key.
- **Before a release:** no. It needs a clock before 1970.

Proposed issue:

> **Title:** The bindings give the core 1 ms where the clock gives zero or a time before 1970
>
> The core refuses a time of zero (`UnixMillis::new`), and the bindings never pass one: `crates/zae-tunnel-native/src/driver.rs` (`now`) gives 1 ms for a clock before 1970, and `crates/zae-tunnel-wasm/src/lib.rs` (`at`) gives 1 ms for anything not finite or under 1. A session then runs dated 1970, and an agent takes every grant as unexpired. Have each binding refuse such a clock, with an error that names the clock, rather than give it to the core: a client fails to start the session, and an agent refuses to serve. A floor later than 1970, such as the release's own date, would catch a clock that a missing battery reset. From the security review, `docs/research/2026-12-08-security-review-before-the-first-release.md`, finding 8. Not needed before the first release.
>
> Issue: #243

### 9. On Windows, a folder that `ZAE_TUNNEL_CONFIG_DIR` names is not made its user's alone

- **Breaks:** `docs/reference/config.md:7`, "Everything that `zae-tunnel` keeps is in one folder of the user's own, in files that only that user can read", and the trust page's "in a file that only its user can read" for `registration.json` and the refresh token.
- **Where:** `crates/zae-tunnel-native/src/files.rs:51-67`: on Windows a folder is made with the permissions it inherits, which under `%LOCALAPPDATA%` are the user's alone, and under another folder, as `C:\srv\desk`, may let every user of the machine read.
- **What an attacker or a mistake gets:** another user of a Windows machine reads `registration.json`, so can serve the tunnel and read what clients send it, or reads the refresh token in `sign-in/`.
- **Before a release:** no. It needs Windows, a folder named by the variable, and a parent folder that others can read.

Proposed issue:

> **Title:** On Windows, the configuration folder named by ZAE_TUNNEL_CONFIG_DIR is not its user's alone
>
> `private_folder` in `crates/zae-tunnel-native/src/files.rs` sets mode 0700 on Unix, and on Windows lets a new folder inherit its parent's permissions. Under `%LOCALAPPDATA%` that is the user's alone; under a folder that `ZAE_TUNNEL_CONFIG_DIR` names elsewhere, others may read `registration.json` and `sign-in/`. Set an explicit DACL on Windows (the user, SYSTEM and Administrators, with inheritance from the parent cut), or say in `docs/reference/config.md` that the variable's folder must be the user's alone on Windows. From the security review, `docs/research/2026-12-08-security-review-before-the-first-release.md`, finding 9. Not needed before the first release.
>
> Issue: #244

### 10. Two claims of the trust page hold only as worded: the broker's role alone, and a copied key

- **Breaks:** nothing false, but each reads as more than the code gives, and ticket #92 asks for both to be read closely.
- **Where:** `docs/architecture.md:26`, "In the deployment's own permissions, the broker's role alone may start a session to a tunnel": true of the roles the construct makes (`broker.ts:351-364`); anyone else in the account with broad rights can start one, which reaches nothing without a grant unless plain access is on, as the page says further down. `docs/architecture.md:69`, `docs/operate.md:218` and `docs/reference/config.md:34`, "A copied key is not detected": nobody is told of a copy, but AWS refuses the old node key once the agent has changed it (`docs/research/2026-12-04-aws-session-behaviour.md`, fact 6), so a copy may stop working then, or a copy that changes it first locks the device out, which the device notices as AWS refusing its node and in time gives the tunnel up.
- **What an attacker or a mistake gets:** an owner who reads the first may think nobody else in the account can start sessions to a device; one who reads the second may think a copy keeps working for ever, or may not recognise a device that AWS suddenly refuses as a sign of one.
- **Before a release:** no.

Proposed issue:

> **Title:** Say on the trust page who else may start a session, and what a copied key leads to
>
> `docs/architecture.md`: (1) after "the broker's role alone may start a session to a tunnel", add that anyone else in the account with rights to start sessions can start one too, which reaches nothing without a grant unless plain access is on. (2) Where it says a copied key is not detected (also `docs/operate.md` and `docs/reference/config.md`), add that AWS refuses the old node key once the agent changes it (`docs/research/2026-12-04-aws-session-behaviour.md`, fact 6), so a copy may stop working then, and that a device that AWS starts refusing may be one whose key a copy changed first. From the security review, `docs/research/2026-12-08-security-review-before-the-first-release.md`, finding 10. Not needed before the first release.
>
> Issue: #245

### 11. `snow`'s requirement, `0.10`, admits the versions that RUSTSEC-2026-0626 affects

- **Breaks:** nothing today: the lock has 0.10.3.
- **Where:** `crates/zae-tunnel-core/Cargo.toml:18`, `snow = { version = "0.10", … }`, which 0.10.0 and 0.10.1 meet.
- **What an attacker or a mistake gets:** a lock that is regenerated with minimal versions, or downgraded by hand, builds the core on a `snow` with a known advisory, which the core's handling makes harmless today ([`snow`](#snow)) but a later change might not.
- **Before a release:** no.

Proposed issue:

> **Title:** Require snow 0.10.3 or later in the core
>
> `crates/zae-tunnel-core/Cargo.toml` asks for `snow = "0.10"`, which 0.10.0 and 0.10.1 meet, and RUSTSEC-2026-0626 affects them. Ask for `0.10.3`, the version the security review read. From the security review, `docs/research/2026-12-08-security-review-before-the-first-release.md`, finding 11. Not needed before the first release.
>
> Issue: #246
