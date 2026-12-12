//! A stand-in for a deployment and a device, for the tests of a client in another language:
//! the broker that the joined tests call, the agent at the other end of each session, and
//! the test app behind it. There is no AWS. Its tunnel is `home`, with the services
//! `echo` and `http` to the test app's services of those names.
//!
//!   cargo run -p zae-tunnel --example stand_in
//!
//! It prints one line of JSON, `{"broker": <its URL>, "token": <an access token it
//! takes>, "nobody": <one it refuses>}`, and then takes one command a line on its
//! standard input, and answers each with one line:
//!
//! - `counts`: what it was asked for, as JSON: `{"sessions": 1, "checked": 0, ...}`;
//! - `drop`: the connections of each session are lost, and it goes on;
//! - `end`: each session ends, as one does that somebody ends in the account;
//! - `refuse <path> <status> <JSON>`: the next call of the path, one of `/sessions`,
//!   `/check`, `/grants` and `/resume`, is answered so;
//! - `protocols <name>...`: the tunnel's agent reports these encryption protocols, the one
//!   it prefers first, and a session gets the first that its client offers, as the broker
//!   chooses. `protocols Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256` is the agent of a
//!   tunnel that requires the hybrid key exchange, and a name that no client of this
//!   release has is one of a later release's. Its agent's cores accept either protocol still;
//! - `require <hybrid|any>`: what `zae-tunnel set --encryption` requires at the tunnel's
//!   device, so that its agent reports and its cores accept those protocols alone;
//! - `grants <name>`: the broker grants this encryption protocol from now on, whatever the
//!   agent reported, as a broker that someone else controls may;
//! - `outside <folder>`: another broker, the client crate's stand-in for one at an issuer
//!   outside the deployment, whose document names no client id and whose issuer takes the
//!   command line's own client document as its client id; and a sign-in to it, kept as the
//!   command line keeps one in its configuration folder `<folder>`. The answer is
//!   `{"broker": <its URL>}`;
//! - `renewed`: what that broker's issuer was last asked for a token and gave, as JSON:
//!   `{"grant_type": ..., "client_id": ..., "access_token": ...}`.
//!
//! An answer is `ok`, JSON, or `error: <why>`. It exits when its standard input ends.

#[allow(dead_code)]
#[path = "../tests/joined/ends.rs"]
mod ends;

// The client crate's stand-in for a deployment, for a broker at an outside issuer.
#[path = "../../zae-tunnel-client/tests/stand_in/mod.rs"]
mod deployment;

use std::{path::Path, time::Duration};

use deployment::{Deployment, get, sign_in_at};
use ends::{Ends, token};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, BufReader, stdin},
    sync::oneshot,
    time::timeout,
};
use zae_tunnel_agent::Encryption;
use zae_tunnel_client::{COMMAND_LINE_CLIENT_DOCUMENT, SignIn};
use zae_tunnel_core::grant::Protocol;

/// The command line's client document as spec #360's decision 56 gives it, which the
/// outside issuer takes as the client id.
const SPEC_CLIENT_DOCUMENT: &str = "https://zeroae.github.io/zae-tunnel/oauth/cli.json";

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.add_app_service("http").await;
    let started = json!({
        "broker": ends.client.broker(),
        "token": "the-access-token",
        "nobody": token("owner-1", "nobody"),
    });
    println!("{started}");

    let mut outside = Vec::new();
    let mut lines = BufReader::new(stdin()).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let answer = match line.trim().strip_prefix("outside ") {
            Some(folder) => signed_in_outside(Path::new(folder))
                .await
                .map(|deployment| {
                    let answer = json!({"broker": deployment.url});
                    outside.push(deployment);
                    answer.to_string()
                }),
            None if line.trim() == "renewed" => renewed(outside.last()),
            None => command(&ends, &line),
        };
        let answer = answer.unwrap_or_else(|why| format!("error: {why}"));
        println!("{answer}");
    }
}

/// A broker at an issuer outside the deployment, and a sign-in to it kept in the
/// configuration folder `folder`, made as `zae-tunnel auth login` makes one.
async fn signed_in_outside(folder: &Path) -> Result<Deployment, String> {
    let deployment = Deployment::outside().await;
    deployment.state().client_id = SPEC_CLIENT_DOCUMENT.to_owned();
    let kept = folder.join("sign-in");
    let sign_in = SignIn::with_client_document(&deployment.url, kept, COMMAND_LINE_CLIENT_DOCUMENT);
    let sign_in = sign_in.map_err(|error| error.to_string())?;
    let (open, opened) = oneshot::channel::<String>();
    let browser = async {
        if let Ok(address) = opened.await {
            get(&sign_in_at(&address).await).await;
        }
    };
    let opens = |address: &str| drop(open.send(address.to_owned()));
    let both = async { tokio::join!(sign_in.sign_in(opens), browser).0 };
    let signed_in = timeout(Duration::from_secs(20), both).await;
    signed_in
        .map_err(|_| "the sign-in does not end".to_owned())?
        .map_err(|error| error.to_string())?;
    Ok(deployment)
}

/// What the outside issuer was last asked for a token, and the access token it last gave.
fn renewed(deployment: Option<&Deployment>) -> Result<String, String> {
    let state = deployment.ok_or("no broker at an outside issuer")?.state();
    let asked = state
        .token_requests
        .last()
        .ok_or("no token was asked for")?;
    let renewed = json!({
        "grant_type": asked.get("grant_type"),
        "client_id": asked.get("client_id"),
        "access_token": state.access_tokens.last(),
    });
    Ok(renewed.to_string())
}

fn command(ends: &Ends, line: &str) -> Result<String, String> {
    if let Some(names) = line.trim().strip_prefix("protocols ") {
        let reported = names
            .split_whitespace()
            .map(|name| serde_json::from_value::<Protocol>(json!(name)).map_err(|e| e.to_string()));
        ends.state().reported = reported.collect::<Result<_, _>>()?;
        return Ok("ok".into());
    }
    if let Some(name) = line.trim().strip_prefix("require ") {
        let encryption: Encryption =
            serde_json::from_value(json!(name)).map_err(|e| e.to_string())?;
        ends.require(encryption);
        return Ok("ok".into());
    }
    if let Some(name) = line.trim().strip_prefix("grants ") {
        let protocol: Protocol = serde_json::from_value(json!(name)).map_err(|e| e.to_string())?;
        ends.state().grants_protocol = Some(protocol);
        return Ok("ok".into());
    }
    let mut words = line.trim().splitn(4, ' ');
    match (words.next(), words.next(), words.next(), words.next()) {
        (Some("counts"), None, ..) => {
            let state = ends.state();
            let counts = json!({
                "sessions": state.asked.len(),
                "checked": state.checked.len(),
                "grants": state.further.len(),
                "resumed": state.resumed.len(),
                "terminated": state.terminated.len(),
            });
            Ok(counts.to_string())
        }
        (Some("drop"), None, ..) => {
            ends.drop_connections();
            Ok("ok".into())
        }
        (Some("end"), None, ..) => {
            ends.end_sessions();
            Ok("ok".into())
        }
        (Some("refuse"), Some(path), Some(status), Some(answer)) => {
            let path = match path {
                "/sessions" => "/sessions",
                "/check" => "/check",
                "/grants" => "/grants",
                "/resume" => "/resume",
                _ => return Err(format!("no such path: {path}")),
            };
            let status = status.parse().map_err(|_| "no status".to_owned())?;
            let answer: Value = serde_json::from_str(answer).map_err(|e| e.to_string())?;
            ends.state().refusals.insert(path, (status, answer));
            Ok("ok".into())
        }
        _ => Err(format!("no such command: {line}")),
    }
}
