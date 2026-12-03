//! The metadata document, and what the handler answers elsewhere.

mod alone;

use lambda_http::{Body, Request, Response, http::StatusCode};
use serde_json::{Value, json};
use zae_tunnel_broker::SignIn;

async fn ask(method: &str, path: &str) -> Response<Body> {
    let broker = alone::broker(SignIn {
        issuer: "https://cognito-idp.us-east-1.amazonaws.com/us-east-1_Pool".into(),
        address: "https://zae-tunnel-test-1a2b3c4d.auth.us-east-1.amazoncognito.com".into(),
        client_id: "the-client".into(),
        scope: "zae-tunnel-test/broker".into(),
    });
    let request = Request::new(Body::Empty);
    let (mut head, body) = request.into_parts();
    head.method = method.parse().unwrap();
    head.uri = format!("https://broker.example{path}").parse().unwrap();
    broker.handle(Request::from_parts(head, body)).await
}

#[tokio::test]
async fn the_metadata_document_says_how_to_sign_in_and_which_build_answers() {
    let answer = ask("GET", "/.well-known/zae-tunnel").await;

    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(answer.headers()["content-type"], "application/json");
    let document: Value = serde_json::from_slice(answer.body()).unwrap();
    assert_eq!(
        document,
        json!({
            "build": "the-build",
            "client_id": "the-client",
            "scope": "zae-tunnel-test/broker",
            "authorization_server": {
                "issuer": "https://cognito-idp.us-east-1.amazonaws.com/us-east-1_Pool",
                "authorization_endpoint": "https://zae-tunnel-test-1a2b3c4d.auth.us-east-1.amazoncognito.com/oauth2/authorize",
                "token_endpoint": "https://zae-tunnel-test-1a2b3c4d.auth.us-east-1.amazoncognito.com/oauth2/token",
                "revocation_endpoint": "https://zae-tunnel-test-1a2b3c4d.auth.us-east-1.amazoncognito.com/oauth2/revoke",
                "jwks_uri": "https://cognito-idp.us-east-1.amazonaws.com/us-east-1_Pool/.well-known/jwks.json",
                "scopes_supported": ["zae-tunnel-test/broker"],
                "response_types_supported": ["code"],
                "grant_types_supported": ["authorization_code", "refresh_token"],
                "token_endpoint_auth_methods_supported": ["none"],
                "revocation_endpoint_auth_methods_supported": ["none"],
                "code_challenge_methods_supported": ["S256"],
            },
        })
    );
}

#[tokio::test]
async fn any_other_call_is_not_found() {
    for (method, path) in [
        ("GET", "/"),
        ("GET", "/tunnels/"),
        ("DELETE", "/tunnels"),
        ("GET", "/.well-known/zae-tunnel/more"),
        ("GET", "/prod/.well-known/zae-tunnel"),
        ("POST", "/.well-known/zae-tunnel"),
    ] {
        let answer = ask(method, path).await;
        assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{method} {path}");
    }
}
