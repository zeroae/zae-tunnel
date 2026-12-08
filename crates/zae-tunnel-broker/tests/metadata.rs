//! The metadata document, and what the handler answers elsewhere.

mod alone;
mod gateway;

use lambda_http::{Body, Response, http::StatusCode, request};
use serde_json::{Value, json};

/// Asks with no token, which API Gateway passes on at the document's path.
async fn ask(method: &str, path: &str) -> Response<Body> {
    ask_at(json!("broker.example"), method, path, json!({})).await
}

/// Asks at a domain name, with headers of the caller's.
async fn ask_at(domain: Value, method: &str, path: &str, headers: Value) -> Response<Body> {
    let mut event = gateway::event("a-person", method, path, "");
    let context = event["requestContext"].as_object_mut().unwrap();
    context.remove("authorizer");
    context.insert("domainName".into(), domain);
    let given = event["headers"].as_object_mut().unwrap();
    given.extend(headers.as_object().unwrap().clone());
    let request = request::from_str(&event.to_string()).unwrap();
    alone::broker(gateway::sign_in()).handle(request).await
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
            "scope": "https://broker.example/broker",
            // Every address of the broker, as a client writes it, whichever it was asked at.
            "addresses": [
                "https://abcde12345.execute-api.us-east-1.amazonaws.com",
                "https://broker.example",
            ],
            "post_logout_redirect_uris": [
                "http://127.0.0.1:21894/signed-out",
                "http://127.0.0.1:26631/signed-out",
            ],
            "authorization_server": {
                "issuer": "https://cognito-idp.us-east-1.amazonaws.com/us-east-1_Pool",
                "authorization_endpoint": "https://zae-tunnel-test-1a2b3c4d.auth.us-east-1.amazoncognito.com/oauth2/authorize",
                "token_endpoint": "https://zae-tunnel-test-1a2b3c4d.auth.us-east-1.amazoncognito.com/oauth2/token",
                "revocation_endpoint": "https://zae-tunnel-test-1a2b3c4d.auth.us-east-1.amazoncognito.com/oauth2/revoke",
                "logout_endpoint": "https://zae-tunnel-test-1a2b3c4d.auth.us-east-1.amazoncognito.com/logout",
                "jwks_uri": "https://cognito-idp.us-east-1.amazonaws.com/us-east-1_Pool/.well-known/jwks.json",
                "scopes_supported": ["https://broker.example/broker"],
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
async fn the_scope_is_the_one_of_the_address_that_api_gateway_was_asked_at() {
    for (domain, address) in [
        ("broker.example", "https://broker.example"),
        // As a caller may write it.
        ("Broker.EXAMPLE", "https://broker.example"),
        (
            "abcde12345.execute-api.us-east-1.amazonaws.com",
            "https://abcde12345.execute-api.us-east-1.amazonaws.com",
        ),
    ] {
        // What the caller says of itself changes nothing.
        let headers = json!({
            "host": "another.example",
            "x-forwarded-host": "another.example",
            "forwarded": "host=another.example",
        });
        let answer = ask_at(json!(domain), "GET", "/.well-known/zae-tunnel", headers).await;

        assert_eq!(answer.status(), StatusCode::OK, "{domain}");
        let document: Value = serde_json::from_slice(answer.body()).unwrap();
        let scope = format!("{address}/broker");
        assert_eq!(document["scope"], scope);
        let server = &document["authorization_server"];
        assert_eq!(server["scopes_supported"], json!([scope]));
        // The broker's addresses are the same at each of them.
        let addresses = [
            "https://abcde12345.execute-api.us-east-1.amazonaws.com",
            "https://broker.example",
        ];
        assert_eq!(document["addresses"], json!(addresses));
    }
}

#[tokio::test]
async fn an_address_that_is_not_the_brokers_own_answers_no_call() {
    let calls = [
        ("GET", "/.well-known/zae-tunnel"),
        ("GET", "/.well-known/jwks.json"),
        ("GET", "/tunnels"),
        ("POST", "/tunnels"),
        ("DELETE", "/tunnels"),
        ("POST", "/check"),
        ("POST", "/sessions"),
    ];
    for domain in [
        json!("another.example"),
        json!("broker.example.another.example"),
        json!("broker.example/broker"),
        json!(""),
        json!(null),
    ] {
        for (method, path) in calls {
            // With a token that API Gateway took, which one for another of the broker's
            // addresses is.
            for token in [true, false] {
                let mut event = gateway::event("a-person", method, path, r#"{"name": "home"}"#);
                event["headers"]["host"] = json!("broker.example");
                let context = event["requestContext"].as_object_mut().unwrap();
                context.insert("domainName".into(), domain.clone());
                if !token {
                    context.remove("authorizer");
                }
                let request = request::from_str(&event.to_string()).unwrap();
                let answer = alone::broker(gateway::sign_in()).handle(request).await;

                let case = format!("{domain} {method} {path} {token}");
                assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{case}");
                let body: Value = serde_json::from_slice(answer.body()).unwrap();
                assert_eq!(body["error"], "not_found", "{case}");
            }
        }
    }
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
        ("POST", "/.well-known/jwks.json"),
        ("GET", "/check"),
        ("GET", "/sessions"),
        ("POST", "/sessions/"),
    ] {
        let answer = ask(method, path).await;
        assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{method} {path}");
    }
}

#[tokio::test]
async fn iam_requires_gateway_identity_on_every_owner_operation() {
    let mut config = gateway::sign_in();
    config.authentication = zae_tunnel_broker::Authentication::Iam {
        region: "us-east-1".into(),
    };
    let broker = alone::broker(config);
    let call = |event: Value| broker.handle(request::from_str(&event.to_string()).unwrap());
    let metadata = call(gateway::event("", "GET", "/.well-known/zae-tunnel", "")).await;
    let metadata: Value = serde_json::from_slice(metadata.body()).unwrap();
    assert_eq!(metadata["authentication"], "aws_iam");
    assert!(metadata.get("authorization_server").is_none());
    for (method, path) in [
        ("GET", "/whoami"),
        ("GET", "/tunnels"),
        ("POST", "/tunnels"),
        ("POST", "/check"),
        ("POST", "/sessions"),
        ("POST", "/grants"),
        ("POST", "/resume"),
        ("POST", "/terminate"),
        ("POST", "/remove"),
        ("POST", "/services"),
    ] {
        let jwt = gateway::event("alice", method, path, "{}");
        assert_eq!(
            call(jwt.clone()).await.status(),
            StatusCode::UNAUTHORIZED,
            "{path}"
        );
        let mut unsigned = jwt;
        unsigned["requestContext"]["authorizer"] = Value::Null;
        unsigned["headers"]["authorization"] = json!("AWS4-HMAC-SHA256 Credential=fixture");
        unsigned["headers"]["x-owner"] = json!("alice");
        assert_eq!(
            call(unsigned).await.status(),
            StatusCode::UNAUTHORIZED,
            "{path}"
        );
    }
    let arn = "arn:aws:sts::111122223333:assumed-role/owners/alice";
    let good = gateway::signed_event(arn, "GET", "/whoami", "");
    let response = call(good.clone()).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = serde_json::from_slice(response.body()).unwrap();
    assert_eq!(body["arn"], arn);
    let mut user = good.clone();
    user["requestContext"]["authorizer"]["iam"]["userArn"] =
        json!("arn:aws:iam::111122223333:user/path/alice");
    user["requestContext"]["authorizer"]["iam"]["userId"] = json!("AIDAEXAMPLEALICE");
    assert_eq!(call(user).await.status(), StatusCode::OK);
    for (key, value) in [
        ("userId", Value::Null),
        ("userId", json!("AROAEXAMPLE:bob")),
        ("accountId", json!("444455556666")),
        ("userArn", json!("arn:aws:iam::111122223333:root")),
        (
            "userArn",
            json!("arn:aws:sts::111122223333:assumed-role/a-role/alice"),
        ),
    ] {
        let mut bad = good.clone();
        bad["requestContext"]["authorizer"]["iam"][key] = value;
        assert_eq!(call(bad).await.status(), StatusCode::UNAUTHORIZED, "{key}");
    }
}
