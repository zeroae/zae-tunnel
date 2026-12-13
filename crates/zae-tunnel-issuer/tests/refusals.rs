//! What the issuer refuses while it has no GitHub App: every sign-in, every grant it does
//! not offer, and every token. Run against AWS's emulator.
#![cfg(target_os = "linux")]

mod world;

use reqwest::StatusCode;
use serde_json::Value;
use world::Running;
use zae_tunnel_issuer::Registered;

#[tokio::test(flavor = "multi_thread")]
async fn the_token_endpoint_refuses_client_credentials_and_every_other_grant_it_does_not_offer() {
    let issuer = Running::start().await;
    for grant in [
        "client_credentials",
        "urn:ietf:params:oauth:grant-type:device_code",
        "password",
        "urn:ietf:params:oauth:grant-type:token-exchange",
        "urn:ietf:params:oauth:grant-type:jwt-bearer",
    ] {
        let form = [
            ("grant_type", grant),
            ("client_id", "a-client"),
            ("client_secret", "a-secret"),
            ("scope", "tunnels"),
            ("device_code", "a-code"),
        ];
        let answer = issuer.post("/token", &form).await;
        let status = answer.status();
        let body: Value = answer.json().await.unwrap();
        println!("{grant}: {status} {body}");
        assert_eq!(status, StatusCode::BAD_REQUEST, "{grant}");
        assert_eq!(body["error"], "unsupported_grant_type", "{grant}");
        assert!(body.get("access_token").is_none(), "{grant}");
    }
}

/// An authorization request, as a client sends a person's browser.
fn authorization(pairs: &[(&str, &str)]) -> String {
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    query.extend_pairs(pairs);
    format!("/authorize?{}", query.finish())
}

#[tokio::test(flavor = "multi_thread")]
async fn with_no_github_app_every_authorization_request_is_refused_and_sends_the_browser_nowhere() {
    let issuer = Running::start().await;
    let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
    let well_formed = [
        ("response_type", "code"),
        ("client_id", "https://clients.example.test/cli.json"),
        ("redirect_uri", "http://127.0.0.1:53999/callback"),
        ("scope", "tunnels"),
        ("state", "client-state"),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
        ("resource", "https://broker.example.test"),
    ];
    let requests = [
        authorization(&well_formed),
        authorization(&well_formed[..7]),
        authorization(&[("client_id", "a-registered-client")]),
        authorization(&[]),
    ];
    for request in requests {
        let answer = issuer.get(&request).await;
        let status = answer.status();
        let location = answer.headers().get("location").cloned();
        let text = answer.text().await.unwrap();
        println!("{request}: {status} {text}");
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{request}");
        assert_eq!(location, None, "{request}");
        assert!(text.contains("no GitHub App"), "{text}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_issuer_does_not_serve_is_not_found() {
    let issuer = Running::start().await;
    for (post, path) in [
        (true, "/device_authorization"),
        (true, "/register"),
        (true, "/introspect"),
        (false, "/device"),
        (false, "/github/callback"),
        (false, "/token"),
        (true, "/jwks"),
        (true, "/.well-known/openid-configuration"),
    ] {
        let answer = match post {
            true => issuer.post(path, &[("client_id", "a-client")]).await,
            false => issuer.get(path).await,
        };
        println!(
            "{} {path}: {}",
            if post { "POST" } else { "GET" },
            answer.status()
        );
        assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn with_no_github_app_no_token_is_issued_for_any_client_or_resource() {
    let issuer = Running::start().await;
    let clients = [
        "https://clients.example.test/cli.json",
        "a-registered-client",
    ];
    let resources = ["https://broker.example.test", ""];
    for client in clients {
        for resource in resources {
            let asked = [
                vec![
                    ("grant_type", "authorization_code"),
                    ("code", "a-code-nobody-was-given"),
                    ("redirect_uri", "http://127.0.0.1:53999/callback"),
                    (
                        "code_verifier",
                        "verifier-verifier-verifier-verifier-verifier",
                    ),
                ],
                vec![
                    ("grant_type", "refresh_token"),
                    ("refresh_token", "a-refresh-token-nobody-was-given"),
                ],
            ];
            for mut form in asked {
                form.push(("client_id", client));
                if !resource.is_empty() {
                    form.push(("resource", resource));
                }
                let answer = issuer.post("/token", &form).await;
                let status = answer.status();
                let body: Value = answer.json().await.unwrap();
                println!("{} {client} {resource:?}: {status} {body}", form[0].1);
                assert!(status.is_client_error(), "{status} {body}");
                assert!(body.get("access_token").is_none(), "{body}");
                assert!(body.get("refresh_token").is_none(), "{body}");
            }
        }
    }
    // And nothing is kept that a token could be read from.
    let items = issuer
        .dynamodb
        .scan()
        .table_name(&issuer.table)
        .send()
        .await
        .unwrap();
    assert_eq!(items.count(), 0, "{:?}", items.items());
}

/// The issuer always gives the library a list of the resources it may sign for, since
/// without one the library signs a token for any address a client names. With no broker
/// admitted yet the list is empty, and `oauth-as` 1.2.0 then refuses every resource with
/// `invalid_target`, at the token endpoint before it looks for the client. The client is
/// listed, since the issuer refuses any other before the library sees it. A code the issuer
/// finds nothing of does not reach the library: the check before an exchange refuses it
/// (tests/exchange.rs).
#[tokio::test(flavor = "multi_thread")]
async fn the_library_refuses_every_resource_while_the_issuer_admits_none() {
    let mut issuer = Running::start().await;
    let client = Registered {
        client_id: "a-client".to_owned(),
        redirect_uris: vec!["http://127.0.0.1:53999/callback".to_owned()],
    };
    issuer
        .configure(|settings| settings.clients.registered = vec![client])
        .await;
    for resource in ["https://broker.example.test", &issuer.address] {
        for (grant, error) in [
            (
                [("grant_type", "authorization_code"), ("code", "a-code")],
                "invalid_grant",
            ),
            (
                [
                    ("grant_type", "refresh_token"),
                    ("refresh_token", "a-token"),
                ],
                "invalid_target",
            ),
        ] {
            let mut form = grant.to_vec();
            form.extend([("client_id", "a-client"), ("resource", resource)]);
            let answer = issuer.post("/token", &form).await;
            let status = answer.status();
            let body: Value = answer.json().await.unwrap();
            println!("{} {resource}: {status} {body}", grant[0].1);
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(body["error"], error);
            assert!(body.get("access_token").is_none(), "{body}");
        }
    }
}

/// A client's id reaches the store before anything has checked it, and a key of
/// DynamoDB's is 2048 bytes at most.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_id_longer_than_a_key_of_the_table_is_refused_as_unknown() {
    let issuer = Running::start().await;
    let long = "c".repeat(3000);
    let form = [
        ("grant_type", "refresh_token"),
        ("refresh_token", "a-token"),
        ("client_id", long.as_str()),
    ];
    let answer = issuer.post("/token", &form).await;
    let status = answer.status();
    let body: Value = answer.json().await.unwrap();
    println!("a client id of {} bytes: {status} {body}", long.len());
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "invalid_client");
}
