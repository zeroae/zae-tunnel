//! PROTOTYPE (issue #352). The client library the command line is made of, pointed
//! at the issuer over a socket on loopback: another author's OAuth client (`oauth2`)
//! judges the issuer's answers, which the library's own trial never had.
//!
//!   cargo test -p zae-tunnel-issuer --test command_line -- --nocapture

#![cfg(target_os = "linux")]

mod world;

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{Json, Router, body::Bytes, extract::State, response::IntoResponse, routing::get};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use http::{StatusCode, header};
use serde_json::{Value, json};
use url::Url;
use world::{APP, CLIENT_ID, CLIENT_SECRET, Emulator, INSTALLATION, Team, World};
use zae_tunnel_client::{Error, SignIn};
use zae_tunnel_issuer::{
    Issuer, Policy,
    github::{App, GitHub},
    keys::{Key, TokenKey},
    store::Store,
};

const CLI: &str = "https://clients.example.test/documents/cli.json";
const ALICE: u64 = 1001;
const TEAM: u64 = 501;

/// The issuer behind a socket, as API Gateway would hand it each request.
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

/// What a browser does with the address the command line opens: follows each
/// redirect, and brings the issuer's cookie back to the issuer.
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
            cookie = set
                .to_str()
                .ok()
                .and_then(|set| set.split(';').next())
                .map(str::to_owned);
        }
        match answer.headers().get(header::LOCATION) {
            Some(location) if answer.status() == StatusCode::FOUND => {
                address = location.to_str().unwrap().to_owned();
            }
            // The command line's own page, at the end.
            _ => return answer.text().await.unwrap(),
        }
    }
    panic!("the browser was sent around too long: {address}");
}

fn claims(token: &str) -> Value {
    let payload = token.split('.').nth(1).unwrap();
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).unwrap()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_client_library_signs_in_renews_and_is_refused_through_the_real_issuer() {
    // The stand-in browser's client is built with TLS it never uses.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let emulator = Emulator::start();
    let dynamodb = emulator.table("issuer").await;
    let (app_key, app_public) = emulator.key().await;
    let (token_key, _) = emulator.key().await;
    let document = json!({
        "client_id": CLI,
        "client_name": "zae-tunnel (proof)",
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
            Team {
                slug: "tunnel-a".to_owned(),
                members: HashSet::from([ALICE]),
            },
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

    // The two addresses first: each names the other.
    let issuer_socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer_address = format!("http://{}", issuer_socket.local_addr().unwrap());
    let broker_socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let broker_address = format!("http://{}", broker_socket.local_addr().unwrap());

    let policy: Policy = serde_json::from_value(json!({
        "resources": [{"address": broker_address, "organization": "zae-proof", "teams": ["tunnel-a"]}],
        "clients": {"documents": [CLI]},
        // A minute and a second: the client renews a minute early, so a second later.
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
    let mut made = Issuer::new(
        &issuer_address,
        policy,
        store,
        keys,
        GitHub::new(app).unwrap(),
    )
    .await
    .unwrap();
    made.fetch_documents_from(
        "https://clients.example.test/documents/",
        &format!("{github}documents/"),
    );
    let router = Router::new().fallback(issuer).with_state(Arc::new(made));
    tokio::spawn(async move { axum::serve(issuer_socket, router).await.unwrap() });

    // A broker that says only where to sign in, as a real one does with no token.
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

    // From the broker's address alone, with the client's own document as its id.
    let folder = tempfile::tempdir().unwrap();
    let sign_in = SignIn::with_client_document(&broker_address, folder.path(), Some(CLI)).unwrap();
    let issuer_for_browser = issuer_address.clone();
    let opened = sign_in.sign_in(move |address| {
        println!("the command line opens: {address}");
        tokio::spawn(browser(address.to_owned(), issuer_for_browser));
    });
    tokio::time::timeout(Duration::from_secs(20), opened)
        .await
        .expect("in time")
        .expect("a sign-in");
    let first = sign_in.access_token().await.unwrap();
    let seen = claims(first.secret());
    println!("claims: {seen:#}");
    assert_eq!(seen["iss"], issuer_address);
    assert_eq!(seen["aud"], broker_address);
    assert_eq!(seen["sub"], "github:1001");
    assert_eq!(seen["client_id"], CLI);
    assert_eq!(world.lock().unwrap().fetched["cli.json"], 1);

    // A renewal, with no secret.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let renewed = sign_in.access_token().await.unwrap();
    assert_ne!(renewed.secret(), first.secret());
    assert_eq!(claims(renewed.secret())["sub"], "github:1001");

    // GitHub cannot be asked: no token, and the sign-in is kept.
    world.lock().unwrap().down = true;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let waiting = sign_in.access_token().await.unwrap_err();
    println!("GitHub down: {waiting}");
    assert!(
        matches!(waiting, Error::BrokerUnreachable(_)),
        "{waiting:?}"
    );
    world.lock().unwrap().down = false;
    let back = sign_in.access_token().await.unwrap();
    assert_eq!(claims(back.secret())["sub"], "github:1001");

    // Taken off the team: the next renewal is refused, and says so.
    world
        .lock()
        .unwrap()
        .teams
        .get_mut(&TEAM)
        .unwrap()
        .members
        .remove(&ALICE);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let refused = sign_in.access_token().await.unwrap_err();
    println!("removed: {refused}");
    assert!(matches!(refused, Error::SignInNeeded(_)), "{refused:?}");

    // And a new sign-in is refused with words a person can read.
    let issuer_for_browser = issuer_address.clone();
    let opened = sign_in.sign_in(move |address| {
        tokio::spawn(browser(address.to_owned(), issuer_for_browser));
    });
    let refused = tokio::time::timeout(Duration::from_secs(20), opened)
        .await
        .expect("in time")
        .unwrap_err();
    println!("refused at sign-in: {refused}");
    assert!(
        refused.to_string().contains("alice is not admitted"),
        "{refused}"
    );

    // Put back: signs in again, and signs out by revoking, with no browser.
    world
        .lock()
        .unwrap()
        .teams
        .get_mut(&TEAM)
        .unwrap()
        .members
        .insert(ALICE);
    let issuer_for_browser = issuer_address.clone();
    let opened = sign_in.sign_in(move |address| {
        tokio::spawn(browser(address.to_owned(), issuer_for_browser));
    });
    tokio::time::timeout(Duration::from_secs(20), opened)
        .await
        .expect("in time")
        .expect("a second sign-in");
    assert_eq!(
        claims(sign_in.access_token().await.unwrap().secret())["sub"],
        "github:1001"
    );
    sign_in
        .sign_out(|_| panic!("a sign-out under this issuer opens no browser"))
        .await
        .unwrap();
    assert!(matches!(
        sign_in.access_token().await,
        Err(Error::SignInNeeded(_))
    ));

    // The SDK is installed in a scratch directory only for this optional trial. Each
    // step is a process of its own; the state file carries the SDK's tokens between
    // them while the stand-in for GitHub changes.
    if let Some(script) = std::env::var_os("ZAE_TUNNEL_PROOF_MCP_SDK") {
        let state = folder.path().join("mcp-sdk.json");
        let sdk = |mode: &'static str| {
            let (script, state) = (script.clone(), state.clone());
            let arguments = [
                broker_address.clone(),
                issuer_address.clone(),
                github.clone(),
            ];
            async move {
                let status = tokio::task::spawn_blocking(move || {
                    std::process::Command::new("node")
                        .arg(script)
                        .args(arguments)
                        .arg(mode)
                        .arg(state)
                        .status()
                        .expect("node started")
                })
                .await
                .expect("SDK runner finished");
                assert!(status.success(), "the MCP SDK's step {mode} failed");
            }
        };
        sdk("sign-in").await;
        world.lock().unwrap().down = true;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        sdk("github-down").await;
        world.lock().unwrap().down = false;
        sdk("renew").await;
        world
            .lock()
            .unwrap()
            .teams
            .get_mut(&TEAM)
            .unwrap()
            .members
            .remove(&ALICE);
        sdk("removed").await;
        world
            .lock()
            .unwrap()
            .teams
            .get_mut(&TEAM)
            .unwrap()
            .members
            .insert(ALICE);
    }
}
