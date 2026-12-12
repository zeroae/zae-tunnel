//! API Gateway, in front of the broker.

// Each test program uses a part of it.
#![allow(dead_code)]

use serde_json::{Value, json};
use zae_tunnel_broker::{Issuer, LONGEST_SUBJECT, OutsideIssuer, SignIn};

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

/// What the nodes of a deployment sign as, up to a node's id.
pub fn node_identity(node_role: &str) -> String {
    format!("arn:aws:sts::111122223333:assumed-role/{node_role}/")
}

/// The same, with who signed the call, as API Gateway gave them on 2026-12-03 for a call
/// of a registered node.
pub fn signed_event(user_arn: &str, method: &str, path: &str, body: &str) -> Value {
    let session = user_arn.rsplit('/').next().unwrap_or_default();
    let mut event = event("nobody", method, path, body);
    event["routeKey"] = json!(format!("{method} {path}"));
    event["headers"]["authorization"] = json!("AWS4-HMAC-SHA256 Credential=a-credential");
    event["headers"]["x-amz-security-token"] = json!("a-session-token");
    event["requestContext"]["authorizer"] = json!({
        "iam": {
            "accessKey": "ASIAEXAMPLEEXAMPLE00",
            "accountId": "111122223333",
            "callerId": format!("AROAEXAMPLEEXAMPLE00:{session}"),
            "cognitoIdentity": null,
            "principalOrgId": "aws:PrincipalOrgID",
            "userArn": user_arn,
            "userId": format!("AROAEXAMPLEEXAMPLE00:{session}"),
        },
    });
    event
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
        signed_out: vec![
            "http://127.0.0.1:21894/signed-out".into(),
            "http://127.0.0.1:26631/signed-out".into(),
        ],
    }
}

/// The issuer of a broker at an outside issuer, as its tokens name it.
pub const OUTSIDE: &str = "https://issuer.example/tenant";

/// A broker's issuer outside the deployment, by its address, with no registration of
/// its own there.
pub fn outside() -> OutsideIssuer {
    OutsideIssuer {
        issuer: OUTSIDE.into(),
        addresses: sign_in().addresses,
        scope: "tunnels".into(),
        other_scopes: vec!["offline_access".into()],
        client_id: None,
        subject_claim: None,
    }
}

/// The same, as the broker takes it.
pub fn at(issuer: OutsideIssuer) -> Issuer {
    Issuer::at(issuer).unwrap()
}

/// An event of a person's call at a broker at an outside issuer, with the claims of an
/// access token that names nobody's client: `sub` where there is a subject.
pub fn outside_event(subject: Option<&str>, method: &str, path: &str, body: &str) -> Value {
    let mut event = event("nobody", method, path, body);
    let mut claims = json!({
        "aud": "https://broker.example",
        "iss": OUTSIDE,
        "scope": "tunnels",
    });
    if let Some(subject) = subject {
        claims["sub"] = json!(subject);
    }
    event["requestContext"]["authorizer"]["jwt"] = json!({"claims": claims, "scopes": ["tunnels"]});
    event
}

/// A subject of exactly `LONGEST_SUBJECT` bytes, most of them in characters of two.
pub fn longest_subject() -> String {
    let wide = "é".repeat(LONGEST_SUBJECT / 2);
    format!("{wide}{}", "a".repeat(LONGEST_SUBJECT % 2))
}
