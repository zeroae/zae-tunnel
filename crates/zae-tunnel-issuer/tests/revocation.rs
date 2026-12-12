//! Signing out: a client revokes its refresh token at the issuer, from a machine or from
//! a page. Run against AWS's emulator and the stand-in for GitHub.
#![cfg(target_os = "linux")]

mod world;

use reqwest::{Method, StatusCode, header};
use world::{
    ALICE, BROKER, CLIENT, Running,
    browser::{renew, signed_in},
};

#[tokio::test(flavor = "multi_thread")]
async fn a_refresh_token_revoked_with_its_client_id_renews_no_more_and_an_unknown_one_is_revoked_too()
 {
    let issuer = Running::with_github().await;
    let first = signed_in(&issuer, ALICE, BROKER).await;
    let refresh = first["refresh_token"].as_str().unwrap();
    for token in [refresh, "a-refresh-token-the-issuer-never-gave"] {
        let form = [("token", token), ("client_id", CLIENT)];
        let answer = issuer.post("/revoke", &form).await;
        let status = answer.status();
        println!("{token}: {status} {:?}", answer.text().await.unwrap());
        assert_eq!(status, StatusCode::OK, "{token}");
    }
    let (status, refused) = renew(&issuer, refresh).await;
    println!("a renewal after: {status} {refused}");
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(refused["error"], "invalid_grant");
}

const PAGE: &str = "https://page.example.test";

/// What the issuer answers a page's request from `origin`, preflight or not.
async fn from_page(
    issuer: &Running,
    method: Method,
    path: &str,
    origin: &str,
    form: &[(&str, &str)],
) -> reqwest::Response {
    let url = format!("{}{path}", issuer.address);
    let mut sent = issuer.http.request(method.clone(), url);
    sent = sent.header(header::ORIGIN, origin);
    if method == Method::OPTIONS {
        let method = if path == "/token" || path == "/revoke" {
            "POST"
        } else {
            "GET"
        };
        sent = sent
            .header(header::ACCESS_CONTROL_REQUEST_METHOD, method)
            .header(
                header::ACCESS_CONTROL_REQUEST_HEADERS,
                "mcp-protocol-version",
            );
    } else if method == Method::POST {
        sent = sent.form(form);
    }
    sent.send().await.unwrap()
}

fn allowed(answer: &reqwest::Response, name: header::HeaderName) -> String {
    let value = answer.headers().get(name);
    value
        .map(|value| value.to_str().unwrap().to_owned())
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_of_a_listed_origin_may_read_the_metadata_and_call_the_token_and_revocation_endpoints()
 {
    let issuer = Running::with_github_and(|settings| {
        settings.page_origins = vec![PAGE.to_owned()];
    })
    .await;
    let paths = [
        "/.well-known/oauth-authorization-server",
        "/.well-known/openid-configuration",
        "/token",
        "/revoke",
    ];
    for path in paths {
        let preflight = from_page(&issuer, Method::OPTIONS, path, PAGE, &[]).await;
        let status = preflight.status();
        let origin = allowed(&preflight, header::ACCESS_CONTROL_ALLOW_ORIGIN);
        let methods = allowed(&preflight, header::ACCESS_CONTROL_ALLOW_METHODS);
        let headers = allowed(&preflight, header::ACCESS_CONTROL_ALLOW_HEADERS);
        println!("{path}: {status} origin {origin:?} methods {methods:?} headers {headers:?}");
        assert!(status.is_success(), "{path}");
        assert_eq!(origin, PAGE, "{path}");
        let method = if path.starts_with("/.well-known") {
            "GET"
        } else {
            "POST"
        };
        assert!(
            methods.split(", ").any(|allowed| allowed == method),
            "{path}"
        );
        let headers = headers.to_ascii_lowercase();
        assert!(
            headers
                .split(", ")
                .any(|allowed| allowed == "mcp-protocol-version"),
            "{path}"
        );
        // Elsewhere, a browser is told nothing that lets the page read an answer.
        let elsewhere = "https://elsewhere.example.test";
        let preflight = from_page(&issuer, Method::OPTIONS, path, elsewhere, &[]).await;
        let origin = preflight.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN);
        assert_eq!(origin, None, "{path} from elsewhere");
    }

    let first = signed_in(&issuer, ALICE, BROKER).await;
    let refresh = first["refresh_token"].as_str().unwrap();
    let metadata = "/.well-known/oauth-authorization-server";
    let read = from_page(&issuer, Method::GET, metadata, PAGE, &[]).await;
    let renewal = [
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh),
        ("client_id", CLIENT),
    ];
    let renewed = from_page(&issuer, Method::POST, "/token", PAGE, &renewal).await;
    let renewed_status = renewed.status();
    let renewed_origin = allowed(&renewed, header::ACCESS_CONTROL_ALLOW_ORIGIN);
    let renewed: serde_json::Value = renewed.json().await.unwrap();
    let next = renewed["refresh_token"].as_str().unwrap_or_default();
    let revocation = [("token", next), ("client_id", CLIENT)];
    let revoked = from_page(&issuer, Method::POST, "/revoke", PAGE, &revocation).await;
    for (what, status, origin) in [
        (
            "the metadata",
            read.status(),
            allowed(&read, header::ACCESS_CONTROL_ALLOW_ORIGIN),
        ),
        ("a renewal", renewed_status, renewed_origin),
        (
            "a revocation",
            revoked.status(),
            allowed(&revoked, header::ACCESS_CONTROL_ALLOW_ORIGIN),
        ),
    ] {
        println!("{what} from the page: {status} origin {origin:?}");
        assert_eq!(status, StatusCode::OK, "{what}");
        assert_eq!(origin, PAGE, "{what}");
    }
    let (status, refused) = renew(&issuer, next).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
}
