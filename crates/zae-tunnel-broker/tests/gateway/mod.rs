//! API Gateway, in front of the broker.

// Each test program uses a part of it.
#![allow(dead_code)]

use serde_json::{Value, json};
use zae_tunnel_broker::SignIn;

/// An event as API Gateway's HTTP API sends it, in the format 2.0, with the claims of
/// the access token it verified.
pub fn event(person: &str, method: &str, path: &str, body: &str) -> Value {
    json!({
        "version": "2.0",
        "routeKey": format!("{method} /{{proxy+}}"),
        "rawPath": path,
        "rawQueryString": "",
        "headers": {
            "content-type": "application/json",
            "host": "broker.example",
            "x-forwarded-proto": "https",
        },
        "requestContext": {
            "accountId": "111122223333",
            "apiId": "abcde12345",
            "authorizer": {
                "jwt": {
                    "claims": {
                        "aud": "https://broker.example",
                        "client_id": "the-client",
                        "iss": "https://cognito-idp.us-east-1.amazonaws.com/us-east-1_Pool",
                        "scope": "https://broker.example/broker",
                        "sub": person,
                        "token_use": "access",
                        "username": person,
                    },
                    "scopes": ["https://broker.example/broker"],
                },
            },
            "domainName": "broker.example",
            "domainPrefix": "broker",
            "http": {
                "method": method,
                "path": path,
                "protocol": "HTTP/1.1",
                "sourceIp": "192.0.2.1",
                "userAgent": "curl/8",
            },
            "requestId": "one",
            "routeKey": format!("{method} /{{proxy+}}"),
            "stage": "$default",
            "time": "02/Dec/2026:00:00:00 +0000",
            "timeEpoch": 1796169600000_u64,
        },
        "body": body,
        "isBase64Encoded": false,
    })
}

pub fn sign_in() -> SignIn {
    SignIn {
        issuer: "https://cognito-idp.us-east-1.amazonaws.com/us-east-1_Pool".into(),
        address: "https://zae-tunnel-test-1a2b3c4d.auth.us-east-1.amazoncognito.com".into(),
        client_id: "the-client".into(),
        addresses: vec![
            "https://abcde12345.execute-api.us-east-1.amazonaws.com".into(),
            "https://broker.example".into(),
        ],
        scope: "broker".into(),
    }
}
