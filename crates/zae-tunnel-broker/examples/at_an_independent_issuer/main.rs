//! A deployment whose broker takes the tokens of an OpenID Connect issuer that zae-tunnel
//! does not ship, on loopback, for `scripts/independent-issuer.test.mjs` (#380): the broker
//! of this crate against AWS's emulator, behind a stand-in for API Gateway, and the
//! independent issuer beside it (`issuer.rs`), both over TLS of the test's own
//! certificate authority (`tls.rs`). Nothing here reaches AWS, GitHub or the issuer this
//! repository ships. Linux alone, where the emulator runs.
//!
//!   cargo run -p zae-tunnel-broker --example at_an_independent_issuer
//!
//! It prints one line of JSON, `{"broker", "issuer", "ca", "subject", "client_id",
//! "proxy"}`: `ca` is the path of the certificate authority to trust, `subject` the
//! person's opaque subject at the issuer, `client_id` the client registered there, and
//! `proxy` an HTTP proxy for every request that would leave this machine, which it counts
//! and refuses. Then it takes one command a line on its standard input, and answers each
//! with one line, `ok`, JSON or `error: <why>`:
//!
//! - `deploy <JSON>`: the broker is deployed with the variables that the construct gives
//!   its Lambda, as a JSON object of names and values, all but its addresses, which are
//!   the stand-in's. Until then, API Gateway answers `503`;
//! - `page <origin>`: a page at the origin may call the broker, as `pageOrigins` has it,
//!   and the issuer, where the registered client may come back to `<origin>/`;
//! - `seen`: what the issuer and API Gateway were asked, what either refused, what the
//!   proxy was asked, and the items of the table that say who an owner is:
//!   `{"authorizations", "tokens", "refused", "missed", "outside", "owners"}`, where
//!   `missed` is each path the issuer does not serve that was asked for.
//!
//! It exits when its standard input ends.

#[cfg(target_os = "linux")]
#[path = "../../tests/emulator/mod.rs"]
mod emulator;
#[cfg(target_os = "linux")]
#[allow(dead_code)]
#[path = "../../tests/faults/mod.rs"]
mod faults;
#[cfg(target_os = "linux")]
#[path = "../../tests/gateway/mod.rs"]
mod gateway;

// API Gateway's JWT authorizer, as the joined world has it.
#[cfg(target_os = "linux")]
#[path = "../../../zae-tunnel/tests/joined/authorizer.rs"]
mod authorizer;
#[cfg(target_os = "linux")]
mod front;
#[cfg(target_os = "linux")]
mod issuer;
#[cfg(target_os = "linux")]
mod tls;

/// The life of a registration code, which the emulator's deployment takes from here.
#[cfg(target_os = "linux")]
const LIFE: std::time::Duration = std::time::Duration::from_secs(600);

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("the broker on loopback runs on AWS's emulator, on Linux alone");
    std::process::exit(1);
}

#[cfg(target_os = "linux")]
#[tokio::main(flavor = "current_thread")]
async fn main() {
    use std::{
        collections::HashMap,
        sync::{Arc, Mutex},
    };

    use serde_json::{Value, json};
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader, stdin},
        net::TcpListener,
    };
    use zae_tunnel_broker::OutsideIssuer;

    use crate::{emulator::Deployment, front::Front, issuer::Issuer, tls::Tls};

    // The one provider of TLS that reqwest is built with here.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let (at_issuer, at_broker) = (Tls::bind().await, Tls::bind().await);
    let broker = at_broker.url();
    let issuer = Issuer::new(&at_issuer.url(), vec![broker.clone()]);
    let issuer_url = issuer.state().url.clone();
    let front = Front::new(&broker, &issuer_url, tls::client());
    let routes = issuer.router();
    tokio::spawn(async move { axum::serve(at_issuer, routes).await.unwrap() });
    let routes = front.router();
    tokio::spawn(async move { axum::serve(at_broker, routes).await.unwrap() });

    // Every request that would leave this machine, by its first line.
    let outside = Arc::new(Mutex::new(Vec::<String>::new()));
    let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_url = format!("http://{}", proxy.local_addr().unwrap());
    let asked = Arc::clone(&outside);
    tokio::spawn(async move {
        while let Ok((stream, _)) = proxy.accept().await {
            let asked = Arc::clone(&asked);
            tokio::spawn(async move {
                let mut stream = BufReader::new(stream);
                let mut first = String::new();
                let _ = stream.read_line(&mut first).await;
                asked.lock().unwrap().push(first.trim().to_owned());
                let refused = b"HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\n\r\n";
                let _ = stream.get_mut().write_all(refused).await;
            });
        }
    });

    let started = json!({
        "broker": broker,
        "issuer": issuer_url,
        "ca": tls::authority(),
        "subject": issuer::SUBJECT,
        "client_id": issuer::CLIENT_ID,
        "proxy": proxy_url,
    });
    println!("{started}");

    let mut deployed: Option<Arc<Deployment>> = None;
    let mut lines = BufReader::new(stdin()).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let (command, rest) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
        let answer = match command {
            "deploy" => match serde_json::from_str::<HashMap<String, Value>>(rest) {
                Ok(variables) => {
                    let text = |name: &str| variables.get(name).and_then(Value::as_str);
                    let words = |name: &str| {
                        let words = text(name).unwrap_or_default().split_whitespace();
                        words.map(str::to_owned).collect::<Vec<_>>()
                    };
                    let scope = text("ZAE_TUNNEL_SCOPE").filter(|scope| !scope.is_empty());
                    match (
                        text("ZAE_TUNNEL_ISSUER_AT"),
                        text("ZAE_TUNNEL_ISSUER"),
                        scope,
                    ) {
                        // With no scope to require, every token would pass the authorizer.
                        (Some(_), None, None) => "error: setting ZAE_TUNNEL_SCOPE".to_owned(),
                        (Some(at), None, Some(scope)) => {
                            let outside = OutsideIssuer {
                                issuer: at.to_owned(),
                                // API Gateway's address, which is the stand-in's here.
                                addresses: vec![broker.clone()],
                                scope: scope.to_owned(),
                                other_scopes: words("ZAE_TUNNEL_OTHER_SCOPES"),
                                client_id: text("ZAE_TUNNEL_CLIENT_ID").map(str::to_owned),
                                subject_claim: text("ZAE_TUNNEL_SUBJECT_CLAIM").map(str::to_owned),
                            };
                            let scope = outside.scope.clone();
                            let mut deployment = Deployment::new().await;
                            deployment.at(outside);
                            let deployment = Arc::new(deployment);
                            front.deploy(Arc::clone(&deployment), scope);
                            deployed = Some(deployment);
                            "ok".to_owned()
                        }
                        _ => "error: a broker of one issuer outside the deployment".to_owned(),
                    }
                }
                Err(error) => format!("error: {error}"),
            },
            "page" if !rest.is_empty() => {
                issuer.allow_page(rest);
                front.allow_page(rest);
                "ok".to_owned()
            }
            "seen" => {
                let mut owners = Vec::new();
                if let Some(deployment) = &deployed {
                    let scan = deployment.dynamodb.scan().table_name(&deployment.table);
                    let items = scan.send().await.unwrap().items.unwrap_or_default();
                    for item in items {
                        let text = |name: &str| item.get(name).and_then(|v| v.as_s().ok()).cloned();
                        if text("sk").as_deref() == Some("owner") {
                            owners.push(json!({
                                "pk": text("pk"),
                                "issuer": text("issuer"),
                                "claim": text("claim"),
                                "subject": text("subject"),
                            }));
                        }
                    }
                }
                let state = issuer.state();
                let mut refused = state.refused.clone();
                refused.extend(front.refused());
                json!({
                    "authorizations": state.authorizations,
                    "tokens": state.tokens,
                    "refused": refused,
                    "missed": state.missed,
                    "outside": *outside.lock().unwrap(),
                    "owners": owners,
                })
                .to_string()
            }
            other => format!("error: no command {other:?}"),
        };
        println!("{answer}");
    }
}
