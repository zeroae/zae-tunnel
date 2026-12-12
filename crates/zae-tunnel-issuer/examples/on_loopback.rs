//! The production issuer on loopback, for a test in another language
//! (`scripts/mcp-sdk.test.mjs`): the issuer of this crate against AWS's emulator, with a
//! GitHub App at the stand-in for GitHub, the stand-in site of client documents, and a
//! broker that serves its discovery document (RFC 9728) and nothing else. Nothing here
//! reaches AWS or GitHub, as in this crate's tests, whose world it is (`tests/world`).
//! Linux alone, where the emulator runs.
//!
//!   cargo run -p zae-tunnel-issuer --example on_loopback
//!
//! The issuer admits the team of the tests' organisation to the broker, and takes one
//! client document, `client_document`; `unlisted_document` is served at the same site
//! and not listed. It prints one line of JSON, `{"issuer", "broker", "github", "session",
//! "person", "client_document", "unlisted_document"}`: `session` is the cookie of a
//! browser signed in to GitHub as Alice, a member of the team, and `person` is Alice's subject.
//! Then it takes one command a line on its standard input, and answers each with one
//! line, `ok`, JSON or `error: <why>`:
//!
//! - `github down`: the stand-in for GitHub answers `503`, as in an outage;
//! - `github up`: it answers as GitHub does;
//! - `off the team`: Alice is taken off the team, at GitHub;
//! - `asked`: each request the broker was asked, as `<method> <path>`, and each path the
//!   site of client documents was asked for:
//!   `{"broker": ["GET /.well-known/oauth-protected-resource", ...], "documents": [...]}`.
//!
//! It exits when its standard input ends.

#[cfg(target_os = "linux")]
#[path = "../tests/world/mod.rs"]
mod world;

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("the issuer on loopback runs on AWS's emulator, on Linux alone");
    std::process::exit(1);
}

#[cfg(target_os = "linux")]
#[tokio::main]
async fn main() {
    use std::sync::{Arc, Mutex};

    use axum::{
        Router,
        extract::{Request, State},
        http::{Method, StatusCode, header},
        response::{IntoResponse, Response},
    };
    use serde_json::{Value, json};
    use tokio::io::{AsyncBufReadExt, BufReader, stdin};
    use world::{
        ALICE, Running, TEAM,
        documents::{ORIGIN, Served, document},
        github::{Answering, SESSION},
    };

    /// The broker's discovery document, and each request it was asked.
    type Broker = (Value, Arc<Mutex<Vec<String>>>);

    /// The broker's discovery document, at its one path, and nothing else.
    async fn broker(State((found, asked)): State<Broker>, request: Request) -> Response {
        let path = request.uri().path();
        let request_line = format!("{} {path}", request.method());
        asked.lock().unwrap().push(request_line);
        if request.method() != Method::GET || path != "/.well-known/oauth-protected-resource" {
            return StatusCode::NOT_FOUND.into_response();
        }
        let json = [(header::CONTENT_TYPE, "application/json")];
        (json, found.to_string()).into_response()
    }

    let redirect = "http://127.0.0.1:54321/callback";
    let (listed, unlisted) = ("/cli.json", "/unlisted.json");
    let client_document = format!("{ORIGIN}{listed}");

    // The broker's address first: the issuer admits to it.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let (admitted, documents) = (address.clone(), vec![client_document.clone()]);
    let issuer = Running::with_github_and(|settings| {
        settings.admissions[0].addresses = vec![admitted];
        settings.clients.documents = documents;
    })
    .await;
    for path in [listed, unlisted] {
        let served = Served::document(&document(path, &[redirect]));
        issuer.documents.serve(path, served);
    }

    let found = json!({
        "resource": address,
        "authorization_servers": [issuer.address],
        "scopes_supported": ["tunnels"],
        "bearer_methods_supported": ["header"],
        "zae_tunnel": {"build": "on loopback", "addresses": [address]},
    });
    let asked = Arc::new(Mutex::new(Vec::new()));
    let router = Router::new()
        .fallback(broker)
        .with_state((found, Arc::clone(&asked)));
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

    let started = json!({
        "issuer": issuer.address,
        "broker": address,
        "github": issuer.github().address,
        "session": format!("{SESSION}={ALICE}"),
        "person": format!("github:{ALICE}"),
        "client_document": client_document,
        "unlisted_document": format!("{ORIGIN}{unlisted}"),
    });
    println!("{started}");

    let mut lines = BufReader::new(stdin()).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let answer = match line.trim() {
            "github down" => {
                issuer.github().answering(Answering::Unavailable);
                "ok".to_owned()
            }
            "github up" => {
                issuer.github().answering(Answering::AsGitHub);
                "ok".to_owned()
            }
            "off the team" => {
                let mut github = issuer.github().world();
                let team = github.teams.iter_mut().find(|team| team.slug == TEAM);
                team.unwrap().members.remove(&ALICE);
                "ok".to_owned()
            }
            "asked" => json!({
                "broker": *asked.lock().unwrap(),
                "documents": issuer.documents.asked(),
            })
            .to_string(),
            other => format!("error: no command {other:?}"),
        };
        println!("{answer}");
    }
}
