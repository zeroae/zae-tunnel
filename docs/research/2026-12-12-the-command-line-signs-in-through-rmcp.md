# The command line signs in through `rmcp`: the trial of #372

What the trial of spec #360's decision 48 found for the command line, in ticket #372 ("The command line signs in from the host alone, through `rmcp`'s auth where the trial passes"): point by point, which steps of the sign-in are the MCP Rust SDK's, `rmcp` 3.13.0 with its `auth` feature, which stayed our code and why, and the recipe and result of the run against the proof's own issuer at `59d1574`. Point 4 of the decision is the page's (#373), and is in `2026-12-12-the-page-signs-in-through-the-mcp-sdk.md`.

Everything here was run on 2026-12-12, on Linux aarch64, with this branch's build. No AWS was used: the run against the proof's issuer used AWS's emulator on loopback, installed by `scripts/install-aws-emulator.sh`, and a stand-in for GitHub.

A step counts as the SDK's only where a test runs it through `rmcp` (the E2 chief of staff, 2026-12-12). Reading `rmcp`'s source passes nothing, and where this note says what `rmcp` does, it is what a test or the run showed.

## Summary

| Point of decision 48                                                                                               | Result for the command line                                                                                                                                                                                                                                                                                                                                                                                         |
| ------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1. Signs in, renews and signs out through the SDK's code, from the host alone, with its own client document        | Passed. The tests of `crates/zae-tunnel-client/tests/sign_in.rs` and `crates/zae-tunnel/tests/program.rs` run every sign-in and renewal through `rmcp`, against both of the stand-in's deployments, and the run of section 4 drove this branch's `zae-tunnel` binary through the proof's Rust issuer and its GitHub fixture. The revocation and the end of the browser's sign-in stay our code: `rmcp` has neither. |
| 2. Each check holds by a test that fails without it                                                                | Passed: each check was broken once in the code, and its test failed (section 2).                                                                                                                                                                                                                                                                                                                                    |
| 3. `auth` alone, no transport, no second `oauth2` and no second runtime in `Cargo.lock`, made-up endpoints refused | Passed in behaviour, with a packaging exception: `auth` compiles only beside `client` (section 3). No transport, no second `oauth2`, no second runtime; the endpoints `rmcp` makes up are never asked.                                                                                                                                                                                                              |

No step stayed on the `oauth2` crate's requests. The crate stays a direct dependency of the client at the one version `rmcp` uses, 5.0.0, for the types that hand `rmcp` a kept refresh token and for a sign-out's random `state`.

## 1. What the SDK does, and what stays ours

`SignIn` keeps its API (`SignIn::new`, `sign_in`, `access_token`, `addresses`, `sign_out`) and gains two calls: `SignIn::with_client_document`, which the command line calls with `https://zeroae.github.io/zae-tunnel/oauth/cli.json` (decision 56), and `SignIn::sign_out_with`, which says what a sign-out left as it is. A third, `SignIn::access_token_and_expiry`, came after the trial, with `auth token --json` (#386). Behind them, `crates/zae-tunnel-client/src/sign_in/server.rs` calls five of `rmcp`'s `AuthorizationManager` operations, and never its `AuthorizationSession`, `AuthClient`, `register_client` or `resolve_metadata`:

| Step                      | `rmcp`'s operation                                                                                                                                                   | Ours around it                                                                                                                                                                                                                                    |
| ------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| The broker's document     | none: `rmcp` is handed the document ours read                                                                                                                        | `sign_in/discovery.rs`: the answer that counts as the document (a `200` holding `resource`), the fallback to `/.well-known/zae-tunnel`, `resource` equal to the address asked at, exactly one issuer, `https` unless on this machine, no redirect |
| The issuer's metadata     | `resolve_metadata_from_challenge`, given a `resource_metadata` pointer to the broker's own document, which finds the metadata in MCP's order and checks its `issuer` | The source must be the broker's document, never endpoints made up from its address; `issuer` exactly equal; the endpoints `https` and the authorization and sign-out pages with nothing after their path                                          |
| The client id             | none                                                                                                                                                                 | `zae_tunnel.client_id`, else the command line's own document where the issuer takes documents, else stop before a browser opens, naming both remedies                                                                                             |
| The authorization request | `configure_client` and `get_authorization_url`: PKCE with S256, `state`, every scope of the broker's, `resource`                                                     | the loopback redirect and the page the browser comes back to (`sign_in/callback.rs`), which now keeps the answer's `iss`                                                                                                                          |
| The code's exchange       | `exchange_code_for_token_with_issuer`, with RFC 9207's check of `iss` and `resource`                                                                                 | the token's `aud` and `iss` (`sign_in/token.rs`); the issuer's own words of a refusal                                                                                                                                                             |
| A renewal                 | `refresh_token`, with `resource`, from the kept refresh token handed to it in an `InMemoryCredentialStore`                                                           | the kept file, the client id and issuer worked out again, the token's `aud` and `iss`; only `invalid_grant` (`TokenRefreshRejected`) is "sign-in needed"                                                                                          |
| Signing out               | none                                                                                                                                                                 | revocation (RFC 7009) where the metadata lists a `revocation_endpoint`, and the end of the browser's sign-in where the broker lists return addresses, as before                                                                                   |

Every request `rmcp` makes goes through `sign_in/wire.rs`, our `OAuthHttpClient`. It answers `rmcp`'s request for the broker's document with the one ours read, sends only a request for metadata at the issuer's origin and a request to the token endpoint, by the client's own HTTP, which follows no redirect, and refuses anything else unsent.

What a test showed of `rmcp`, and how the command line meets it:

- **Its own discovery from the host probes the broker and makes up endpoints.** With our discovery replaced by `rmcp`'s `resolve_metadata()` from the broker's address, at a broker that serves no document, `rmcp` asked `/`, `/.well-known/oauth-protected-resource`, `/.well-known/oauth-authorization-server` and `/.well-known/openid-configuration` at the broker, and resolved `LegacyEndpointFallback` with `<broker>/authorize`, `<broker>/token` and `<broker>/register` (the red run of `a_broker_with_no_document_is_unreachable_and_nothing_is_asked_at_endpoints_made_up`). The command line never calls it: `rmcp` gets the pointer to the document ours checked.
- **It takes an issuer with a slash at its end as the same.** With our exact check of `issuer` taken out, `rmcp` took metadata naming `<origin>/` for an issuer named `<origin>`, and a browser was opened (the red run of `the_issuers_metadata_is_read_in_mcps_order_and_taken_only_where_it_names_the_issuer`). It refused the same for an issuer with a path, which `an_issuer_whose_metadata_we_cannot_use_safely_is_a_broker_unreachable` shows. Our check of exact equality stays.
- **It sends `resource` in the token request of a renewal too,** as the broker's address exactly as the broker's document writes it, with no slash added: the stand-ins check it at both requests (`a_person_signs_in_renews_and_signs_out_from_the_brokers_host_alone_at_an_outside_issuer`, `the_sign_in_is_for_the_broker_and_says_so_in_one_form_of_its_url`). The value comes from the document `rmcp` reads, which is why the command line hands `rmcp` that document and does not set the metadata by hand.
- **RFC 9207.** `exchange_code_for_token_with_issuer` refused an answer whose `iss` is another issuer's, and one with no `iss` from an issuer whose metadata says `authorization_response_iss_parameter_supported: true`, and took one with no `iss` from an issuer that does not say so, as the user pool is (`an_answer_of_another_issuer_or_with_no_iss_from_an_issuer_that_sends_one_is_refused`). This is the rule the page has, which the E2 chief of staff asked the command line to follow (#372's comment).
- **PKCE.** `get_authorization_url` refused an issuer that lists its challenge methods without `S256`, before a browser opened, and took one that lists none, with an `S256` challenge all the same (`only_an_issuer_that_lists_its_challenge_methods_without_s256_is_refused`).
- **Its errors are its own words.** `rmcp` wraps a failed token request as `TokenExchangeFailed` or `TokenRefreshFailed` with a string, so `wire.rs` keeps what the token endpoint answered last, and the sign-in says the issuer's own `error` and `error_description`, as release 0.1.x did (`a_code_the_server_does_not_take_is_a_sign_in_needed`, `a_server_that_answers_rubbish_is_a_broker_unreachable`).

## 2. The checks, each red once

Each check was broken in the code, one at a time, and its test run alone; each failed, then passed with the code restored.

| Check broken                                                                          | Test                                                                                                          | What it printed red                                                                                                    |
| ------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------- |
| Exactly one issuer (the first taken)                                                  | `a_document_of_this_release_that_names_other_than_one_issuer_for_its_address_is_refused`                      | a browser opened at `/oauth2/authorize`                                                                                |
| The token's `iss`                                                                     | `a_token_for_another_audience_or_of_another_issuer_is_refused_at_an_outside_issuer`                           | `called Result::unwrap_err() on an Ok value`                                                                           |
| The token's `aud`                                                                     | the same, and `a_sign_in_whose_token_the_broker_would_not_take_is_a_sign_in_needed`                           | `called Result::unwrap_err() on an Ok value`, in both                                                                  |
| No signature, client, `token_use` or scope read (a 0.1.x check put back)              | `a_token_is_taken_whatever_its_signature_client_use_scope_or_life`                                            | `SignInNeeded("the access token BROKEN: read as 0.1.x did")`                                                           |
| The issuer's metadata names it exactly                                                | `the_issuers_metadata_is_read_in_mcps_order_and_taken_only_where_it_names_the_issuer`                         | a browser opened                                                                                                       |
| The client id's order                                                                 | `the_client_id_is_the_brokers_then_the_clients_own_document_and_never_a_registration`                         | `invalid_request` from the stand-in, which took only the broker's client id                                            |
| No registration, where the issuer offers it                                           | the same                                                                                                      | (its second half; no request reached `/register`)                                                                      |
| A renewal answered `503`, `500` or `400` other than `invalid_grant` keeps the sign-in | `a_renewal_the_issuer_could_not_answer_keeps_the_sign_in_and_only_invalid_grant_ends_it`                      | `400 sign-in needed: invalid_client`                                                                                   |
| `S256` (the SDK not shown the list)                                                   | `only_an_issuer_that_lists_its_challenge_methods_without_s256_is_refused`                                     | a browser opened                                                                                                       |
| The `iss` of the answer (the callback's `iss` not passed)                             | `an_answer_of_another_issuer_or_with_no_iss_from_an_issuer_that_sends_one_is_refused`                         | `called Result::unwrap_err() on an Ok value`                                                                           |
| A sign-out says what it left                                                          | `a_sign_out_says_once_what_it_leaves_as_it_is_and_is_complete`                                                | one note of two                                                                                                        |
| What a cut-off sign-out left is removed where there is nothing to revoke at           | `what_a_cut_off_sign_out_left_at_an_issuer_with_no_revocation_endpoint_is_removed`                            | the file stayed                                                                                                        |
| A 0.1.x broker's issuer is a URL of an issuer                                         | `an_issuer_that_is_no_url_of_an_issuer_is_a_broker_unreachable`                                               | refused later, by the wire, not by the document's check                                                                |
| The issuer's endpoints are `https`                                                    | `an_issuer_whose_metadata_we_cannot_use_safely_is_a_broker_unreachable`                                       | a browser opened at `http://sign-in.example/oauth2/authorize`                                                          |
| No endpoint made up from the broker's address (`rmcp`'s discovery let loose)          | `a_broker_with_no_document_is_unreachable_and_nothing_is_asked_at_endpoints_made_up`                          | `rmcp` asked `/` and three well-known paths at the broker                                                              |
| The old path where the standard path gives no document                                | every test at `Deployment::start()`, the stand-in of a 0.1.x broker, which answers `401` at the standard path | (held by the suite)                                                                                                    |
| The command line names its own document                                               | `the_command_line_signs_in_as_its_own_client_document_and_says_what_a_sign_out_leaves` (`program.rs`)         | `sign-in needed: … names no client id to sign in with, and this client names no client ID metadata document: either …` |
| The new files are security controls                                                   | `scripts/security-paths.test.mjs`, with the table's lines for `sign_in/` taken out                            | `crates/zae-tunnel-client/src/sign_in/token.rs: nothing`                                                               |

The first test of the sign-in at an outside issuer, `a_person_signs_in_renews_and_signs_out_from_the_brokers_host_alone_at_an_outside_issuer`, was red before any of this was built (`nothing was opened`) and green after.

## 3. Point 3: what `rmcp` adds to the build

**The packaging exception.** `rmcp = { version = "=3.13.0", default-features = false, features = ["auth"] }` does not compile: `error[E0433]`, since `rmcp`'s `lib.rs` declares `pub mod transport`, where `auth` is, under `#[cfg(any(feature = "client", feature = "server"))]`. With `client` beside it, it compiles. `client` builds `rmcp`'s MCP client service and its handler, which nothing of ours calls; no `transport-*` feature is on, so no MCP transport is built. The pin, in the root `Cargo.toml`, says so. The E2 chief of staff chose this on 2026-12-12.

**What the lock holds**, measured on this branch's `Cargo.lock`:

- `oauth2`: one version, 5.0.0, the one the client had.
- One async runtime, `tokio` 1.54.1; no `async-std`, `smol` or other executor. `reqwest` 0.13.5 and `hyper` 1.13.0, one version each, as before.
- New in the lock: `rmcp` 3.13.0, `async-trait`, `jiff`, `jiff-core`, `jiff-static`, `portable-atomic-util`, `tinyvec`, `unicode-general-category`, `unicode-normalization`, and `wasm-streams`, which `reqwest` takes for WebAssembly alone.
- `cargo-audit audit --deny warnings`, as `scripts/ci/install-cargo-audit.sh` installs it (0.23.0), passed against 1641 advisories.

**Made-up endpoints.** None is ever asked: the command line reads the broker's document itself, hands `rmcp` that document, takes only metadata found from it (`AuthorizationMetadataSource::ProtectedResourceMetadata`), and lets `wire.rs` send nothing else. Section 1 has what `rmcp` asked when its own discovery was let loose.

## 4. The run against the proof's Rust issuer

**Recipe.** The proof's own test world, `crates/zae-tunnel-issuer/tests/world` at `59d1574`, serves the issuer behind axum, the GitHub fixture and AWS's emulator. The trial adds one test beside it, which drives this branch's `zae-tunnel` binary as a person runs it: `auth login <broker>`, `auth whoami --json` and `auth logout <broker>`, with a browser that follows the address the program prints.

1. `git archive 59d1574 | tar -x -C <snapshot>`: a disposable copy of the source, with no git and no change to this repository.
2. In the copy, add the trial's test (Appendix B) and give the issuer's tests `tokio`'s `process` and `io-util` (Appendix A). The issuer, its admission and the GitHub fixture are as pinned. The issuer lists the command line's own document, `https://zeroae.github.io/zae-tunnel/oauth/cli.json`, which the fixture serves (`fetch_documents_from`), since the site does not serve it yet (#377).
3. With AWS's emulator installed (version 1.0.1020), and `cargo build -p zae-tunnel` run on this branch:

   ```sh
   cd <snapshot>
   ZAE_TUNNEL_TRIAL_PROGRAM=<this branch>/target/debug/zae-tunnel \
     cargo test --locked -p zae-tunnel-issuer --test trial_372 -- --nocapture
   ```

**Result.** It passed, in 67 s, most of it two waits of 31 s that put each renewal outside the issuer's retry window of 30 s:

```text
the command line opens: http://127.0.0.1:45605/authorize?response_type=code&client_id=https%3A%2F%2Fzeroae.github.io%2Fzae-tunnel%2Foauth%2Fcli.json&state=A9NRiFgZ-DyvsQ4qO-TiLw&code_challenge=iT8rnUn1mW69UtzPrfhBlQDFrJsosX5irPGFJx56Jx4&code_challenge_method=S256&redirect_uri=http%3A%2F%2F127.0.0.1%3A33289%2Fcallback&scope=tunnels&resource=http%3A%2F%2F127.0.0.1%3A44447
the browser's last page: zae-tunnel has what it needs. You can close this page.
auth login: ok=true stdout="Signed in to http://127.0.0.1:44447. It is the default broker.\n" stderr="To sign in, open this address in a browser on this machine:\n\nhttp://127.0.0.1:45605/authorize?response_type=code&client_id=https%3A%2F%2Fzeroae.github.io%2Fzae-tunnel%2Foauth%2Fcli.json&state=A9NRiFgZ-DyvsQ4qO-TiLw&code_challenge=iT8rnUn1mW69UtzPrfhBlQDFrJsosX5irPGFJx56Jx4&code_challenge_method=
auth whoami (renewal): ok=true stdout="{\n  \"brokers\": [\n    {\n      \"broker\": \"http://127.0.0.1:44447\",\n      \"default\": true,\n      \"error\": null,\n      \"person\": \"somebody the token does not name\"\n    }\n  ],\n  \"default\": \"http://127.0.0.1:44447\"\n}\n" stderr=""
auth whoami (GitHub down): ok=false stdout="{\n  \"brokers\": [\n    {\n      \"broker\": \"http://127.0.0.1:44447\",\n      \"default\": true,\n      \"error\": \"broker unreachable: 127.0.0.1:45605 answered 503\",\n      \"person\": null\n    }\n  ],\n  \"default\": \"http://127.0.0.1:44447\"\n}\n" stderr="http://127.0.0.1:44447 (default): broker unreachable: 127.0.0.1:45605 answered 503\n"
auth whoami (GitHub back): ok=true stdout="{\n  \"brokers\": [\n    {\n      \"broker\": \"http://127.0.0.1:44447\",\n      \"default\": true,\n      \"error\": null,\n      \"person\": \"somebody the token does not name\"\n    }\n  ],\n  \"default\": \"http://127.0.0.1:44447\"\n}\n" stderr=""
auth whoami (removed): ok=false stdout="{\n  \"brokers\": [\n    {\n      \"broker\": \"http://127.0.0.1:44447\",\n      \"default\": true,\n      \"error\": \"sign-in needed: invalid_grant: the sign-in has ended; sign in again\",\n      \"person\": null\n    }\n  ],\n  \"default\": \"http://127.0.0.1:44447\"\n}\n" stderr="http://127.0.0.1:44447 (default): sign-in needed: invalid_grant: the sign-i
the command line opens: http://127.0.0.1:45605/authorize?response_type=code&client_id=https%3A%2F%2Fzeroae.github.io%2Fzae-tunnel%2Foauth%2Fcli.json&state=GqJOSkywIZVrL4vj8i3aAw&code_challenge=KE6Crc0a5kFjJwoASJZULMATC3mbGvsyAD3vJAqmG3M&code_challenge_method=S256&redirect_uri=http%3A%2F%2F127.0.0.1%3A41645%2Fcallback&scope=tunnels&resource=http%3A%2F%2F127.0.0.1%3A44447
the browser's last page: zae-tunnel has what it needs. You can close this page.
auth login (again): ok=true stderr="To sign in, open this address in a browser on this machine:\n\nhttp://127.0.0.1:45605/authorize?response_type=code&client_id=https%3A%2F%2Fzeroae.github.io%2Fzae-tunnel%2Foauth%2Fcli.json&state=GqJOSkywIZVrL4vj8i3aAw&code_challenge=KE6Crc0a5kFjJwoASJZULMATC3mbGvsyAD3vJAqmG3M&code_challenge_method=S256&redirect_uri=http%3A%2F%2F127.0.0.1%3A41645%2Fcallback&scope=
auth logout: ok=true stdout="Signed out of http://127.0.0.1:44447.\n" stderr="http://127.0.0.1:44447 lists no address for a sign-out to come back to, so the browser's sign-in at http://127.0.0.1:45605 was left as it is\n"
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 67.30s
```

So the command line signed in from the broker's address alone at the Rust issuer, through GitHub's fixture, as its own client document, which the issuer fetched once; renewed in a new run of the program; kept its sign-in and opened no browser while GitHub could not be asked, and renewed once it could; was told that sign-in is needed once taken off the team (`invalid_grant`); signed in again; and signed out, with no failure and nothing said of the refresh token, so it was revoked at the issuer's `revocation_endpoint`, and saying that it left the browser's sign-in as it is, since the broker lists no return address. `auth whoami` names "somebody the token does not name" because the proof's token holds no `username`; the names it reads are #374's.

The production issuer is #378's to run the same against.

## Appendix A: the trial's wiring of the proof's manifest

```diff
--- a/crates/zae-tunnel-issuer/Cargo.toml
+++ b/crates/zae-tunnel-issuer/Cargo.toml
@@ -42 +42 @@
-tokio = { version = "1", features = ["net", "sync", "time", "rt-multi-thread"] }
+tokio = { version = "1", features = ["net", "sync", "time", "rt-multi-thread", "process", "io-util"] }
```

## Appendix B: the trial's test, `crates/zae-tunnel-issuer/tests/trial_372.rs`

```rust
//! TRIAL (#372): the command line of branch e2/360-e2-cli-372, as a person runs it, against
//! the proof's issuer and its GitHub fixture at 59d1574, on loopback. The program is
//! named by ZAE_TUNNEL_TRIAL_PROGRAM; the issuer lists the command line's own client
//! document, which the fixture serves in place of zeroae.github.io.

#![cfg(target_os = "linux")]

mod world;

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{Json, Router, body::Bytes, extract::State, response::IntoResponse, routing::get};
use http::{StatusCode, header};
use serde_json::json;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    process::Command,
};
use url::Url;
use world::{APP, CLIENT_ID, CLIENT_SECRET, Emulator, INSTALLATION, Team, World};
use zae_tunnel_issuer::{
    Issuer, Policy,
    github::{App, GitHub},
    keys::{Key, TokenKey},
    store::Store,
};

const CLI: &str = "https://zeroae.github.io/zae-tunnel/oauth/cli.json";
const ALICE: u64 = 1001;
const TEAM: u64 = 501;

async fn issuer(
    State(issuer): State<Arc<Issuer>>,
    request: axum::extract::Request,
) -> impl IntoResponse {
    let (parts, body) = request.into_parts();
    let body = axum::body::to_bytes(body, 1 << 20).await.unwrap();
    let body = lambda_http::Body::Text(String::from_utf8_lossy(&body).into_owned());
    let answer = issuer.handle(http::Request::from_parts(parts, body)).await;
    let (parts, body) = answer.into_parts();
    http::Response::from_parts(parts, axum::body::Body::from(Bytes::copy_from_slice(&body)))
}

/// A browser: follows each redirect, and brings the issuer's cookie back to it.
async fn browser(address: String, issuer: String) -> String {
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let mut address = address;
    let mut cookie = None;
    for _ in 0..6 {
        let mut request = http.get(&address);
        if let Some(cookie) = cookie.as_ref().filter(|_| address.starts_with(&issuer)) {
            request = request.header(header::COOKIE, cookie);
        }
        let answer = request.send().await.unwrap();
        if let Some(set) = answer.headers().get(header::SET_COOKIE) {
            cookie = set.to_str().ok().and_then(|set| set.split(';').next()).map(str::to_owned);
        }
        match answer.headers().get(header::LOCATION) {
            Some(location) if answer.status() == StatusCode::FOUND => {
                address = location.to_str().unwrap().to_owned();
            }
            _ => return answer.text().await.unwrap(),
        }
    }
    panic!("the browser was sent around too long: {address}");
}

fn program(home: &Path, arguments: &[&str]) -> Command {
    let path = std::env::var("ZAE_TUNNEL_TRIAL_PROGRAM").expect("ZAE_TUNNEL_TRIAL_PROGRAM");
    let mut program = Command::new(path);
    program
        .args(arguments)
        .env_clear()
        .env("ZAE_TUNNEL_CONFIG_DIR", home)
        .env("ZAE_TUNNEL_BROWSER", home.join("no-such-browser"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    program
}

struct Run {
    ok: bool,
    stdout: String,
    stderr: String,
}

async fn run(home: &Path, arguments: &[&str]) -> Run {
    let output = program(home, arguments).output().await.unwrap();
    Run {
        ok: output.status.success(),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

/// `auth login`, with the browser at the address it prints.
async fn login(home: &Path, broker: &str, issuer: &str) -> Run {
    let mut child = program(home, &["auth", "login", broker]).spawn().unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let mut stderr = String::new();
    loop {
        let Some(line) = lines.next_line().await.unwrap() else { break };
        stderr.extend([&line, "\n"]);
        if line.starts_with("http") {
            println!("the command line opens: {line}");
            let page = browser(line, issuer.to_owned()).await;
            println!("the browser's last page: {page}");
            break;
        }
    }
    lines.into_inner().read_to_string(&mut stderr).await.unwrap();
    let output = child.wait_with_output().await.unwrap();
    Run {
        ok: output.status.success(),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_command_line_signs_in_renews_and_signs_out_through_rmcp_at_the_proofs_issuer() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let emulator = Emulator::start();
    let dynamodb = emulator.table("issuer").await;
    let (app_key, app_public) = emulator.key().await;
    let (token_key, _) = emulator.key().await;
    let document = json!({
        "client_id": CLI,
        "client_name": "zae-tunnel",
        "redirect_uris": ["http://127.0.0.1:1/callback"],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
        "scope": "tunnels",
    });
    let world = Arc::new(Mutex::new(World {
        organization: ("zae-proof".to_owned(), 77),
        people: HashMap::from([(ALICE, "alice".to_owned())]),
        teams: HashMap::from([(
            TEAM,
            Team { slug: "tunnel-a".to_owned(), members: HashSet::from([ALICE]) },
        )]),
        down: false,
        at_browser: ALICE,
        app: app_public,
        proofs: 0,
        documents: HashMap::from([(
            "cli.json".to_owned(),
            (200, "application/json".to_owned(), document.to_string()),
        )]),
        fetched: HashMap::new(),
    }));
    let github = world::serve(Arc::clone(&world)).await;
    let issuer_socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer_address = format!("http://{}", issuer_socket.local_addr().unwrap());
    let broker_socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let broker_address = format!("http://{}", broker_socket.local_addr().unwrap());
    let policy: Policy = serde_json::from_value(json!({
        "resources": [{"address": broker_address, "organization": "zae-proof", "teams": ["tunnel-a"]}],
        "clients": {"documents": [CLI]},
        "access_token_seconds": 61,
    }))
    .unwrap();
    let kms = aws_sdk_kms::Client::new(&emulator.config);
    let app = App {
        web: Url::parse(&github).unwrap(),
        api: Url::parse(&github).unwrap(),
        id: APP.to_owned(),
        client_id: CLIENT_ID.to_owned(),
        client_secret: CLIENT_SECRET.to_owned(),
        installation: INSTALLATION.to_owned(),
        key: Key::new(kms.clone(), app_key),
    };
    let keys = vec![TokenKey::read(Key::new(kms, token_key)).await.unwrap()];
    let store = Store::new(dynamodb, "issuer");
    let mut made = Issuer::new(&issuer_address, policy, store, keys, GitHub::new(app).unwrap())
        .await
        .unwrap();
    // The command line's own document, served by the fixture in place of the site.
    made.fetch_documents_from("https://zeroae.github.io/zae-tunnel/oauth/", &format!("{github}documents/"));
    let router = Router::new().fallback(issuer).with_state(Arc::new(made));
    tokio::spawn(async move { axum::serve(issuer_socket, router).await.unwrap() });
    let resource = json!({
        "resource": broker_address,
        "authorization_servers": [issuer_address],
        "scopes_supported": ["tunnels"],
        "bearer_methods_supported": ["header"],
        "zae_tunnel": {"build": "stand-in", "addresses": [broker_address]},
    });
    let router = Router::new().route(
        "/.well-known/oauth-protected-resource",
        get(move || async move { Json(resource) }),
    );
    tokio::spawn(async move { axum::serve(broker_socket, router).await.unwrap() });
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let kept = || std::fs::read_dir(home.join("sign-in")).map(|it| it.count()).unwrap_or(0);

    // Point 1: from the broker's host alone, as the command line's own document.
    let signed_in = login(home, &broker_address, &issuer_address).await;
    println!("auth login: ok={} stdout={:?} stderr={:?}", signed_in.ok, signed_in.stdout, signed_in.stderr);
    assert!(signed_in.ok);
    assert_eq!(world.lock().unwrap().fetched["cli.json"], 1);
    assert_eq!(kept(), 1);

    // A renewal: each run of the program holds no access token, so it renews.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let whoami = run(home, &["auth", "whoami", "--json"]).await;
    println!("auth whoami (renewal): ok={} stdout={:?} stderr={:?}", whoami.ok, whoami.stdout, whoami.stderr);
    assert!(whoami.ok);

    // GitHub cannot be asked: the renewal fails, the sign-in is kept, no browser opens.
    world.lock().unwrap().down = true;
    tokio::time::sleep(Duration::from_millis(31_000)).await;
    let down = run(home, &["auth", "whoami", "--json"]).await;
    println!("auth whoami (GitHub down): ok={} stdout={:?} stderr={:?}", down.ok, down.stdout, down.stderr);
    assert_eq!(kept(), 1);
    assert!(!down.stderr.contains("To sign in"));
    world.lock().unwrap().down = false;
    let back = run(home, &["auth", "whoami", "--json"]).await;
    println!("auth whoami (GitHub back): ok={} stdout={:?} stderr={:?}", back.ok, back.stdout, back.stderr);
    assert!(back.ok);

    // Taken off the team: invalid_grant, sign-in needed.
    world.lock().unwrap().teams.get_mut(&TEAM).unwrap().members.remove(&ALICE);
    tokio::time::sleep(Duration::from_millis(31_000)).await;
    let removed = run(home, &["auth", "whoami", "--json"]).await;
    println!("auth whoami (removed): ok={} stdout={:?} stderr={:?}", removed.ok, removed.stdout, removed.stderr);

    // Put back: signs in again, then signs out, with no browser.
    world.lock().unwrap().teams.get_mut(&TEAM).unwrap().members.insert(ALICE);
    let again = login(home, &broker_address, &issuer_address).await;
    println!("auth login (again): ok={} stderr={:?}", again.ok, again.stderr);
    assert!(again.ok);
    let logout = run(home, &["auth", "logout", &broker_address]).await;
    println!("auth logout: ok={} stdout={:?} stderr={:?}", logout.ok, logout.stdout, logout.stderr);
    assert!(logout.ok);
    assert_eq!(kept(), 0);
    assert!(!logout.stderr.contains("open this address"));
}
```
