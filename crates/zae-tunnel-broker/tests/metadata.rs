//! The metadata document, and what the handler answers elsewhere.

mod alone;
mod gateway;

use lambda_http::{Body, Response, http::StatusCode, request};
use serde_json::{Value, json};
use zae_tunnel_broker::{Issuer, OutsideIssuer, TOKENS_OWN_CLAIMS};

/// Asks a broker at an outside issuer, with no token, at one of its addresses.
async fn ask_outside(issuer: OutsideIssuer, domain: &str, path: &str) -> Response<Body> {
    let mut event = gateway::event("a-person", "GET", path, "");
    let context = event["requestContext"].as_object_mut().unwrap();
    context.remove("authorizer");
    context.insert("domainName".into(), json!(domain));
    let request = request::from_str(&event.to_string()).unwrap();
    alone::broker(gateway::at(issuer)).handle(request).await
}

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

/// RFC 9728's document, at the path it names, at each of the broker's addresses (spec
/// #360, decisions 3 and 38).
#[tokio::test]
async fn the_standard_path_says_at_each_address_which_issuer_signs_in_to_it() {
    for (domain, address) in [
        ("broker.example", "https://broker.example"),
        ("Broker.EXAMPLE", "https://broker.example"),
        (
            "abcde12345.execute-api.us-east-1.amazonaws.com",
            "https://abcde12345.execute-api.us-east-1.amazonaws.com",
        ),
    ] {
        let headers = json!({"host": "another.example"});
        let path = "/.well-known/oauth-protected-resource";
        let answer = ask_at(json!(domain), "GET", path, headers).await;

        assert_eq!(answer.status(), StatusCode::OK, "{domain}");
        assert_eq!(answer.headers()["content-type"], "application/json");
        let document: Value = serde_json::from_slice(answer.body()).unwrap();
        assert_eq!(
            document,
            json!({
                "resource": address,
                "authorization_servers": [
                    "https://cognito-idp.us-east-1.amazonaws.com/us-east-1_Pool",
                ],
                // What a client asks for at this address: the user pool gives the scope
                // of one address only to a sign-in for that one.
                "scopes_supported": [format!("{address}/broker")],
                "bearer_methods_supported": ["header"],
                "zae_tunnel": {
                    "build": "the-build",
                    "addresses": [
                        "https://abcde12345.execute-api.us-east-1.amazonaws.com",
                        "https://broker.example",
                    ],
                    "client_id": "the-client",
                    "post_logout_redirect_uris": [
                        "http://127.0.0.1:21894/signed-out",
                        "http://127.0.0.1:26631/signed-out",
                    ],
                },
            }),
            "{domain}"
        );
    }
}

/// At an issuer outside the deployment the document names that one issuer, by its URL
/// as given, and the scopes as given: the same at every address, since such an issuer
/// tells one broker from another by `aud` alone (spec #360, decisions 3, 4 and 40).
/// What is the own pool's alone is not in it: no return addresses for signing out, and
/// no client id where the operator gave none.
#[tokio::test]
async fn at_an_outside_issuer_the_standard_path_names_it_and_its_scopes() {
    for (domain, address) in [
        ("broker.example", "https://broker.example"),
        (
            "abcde12345.execute-api.us-east-1.amazonaws.com",
            "https://abcde12345.execute-api.us-east-1.amazonaws.com",
        ),
    ] {
        let path = "/.well-known/oauth-protected-resource";
        let answer = ask_outside(gateway::outside(), domain, path).await;

        assert_eq!(answer.status(), StatusCode::OK, "{domain}");
        assert_eq!(answer.headers()["content-type"], "application/json");
        let document: Value = serde_json::from_slice(answer.body()).unwrap();
        assert_eq!(
            document,
            json!({
                "resource": address,
                "authorization_servers": ["https://issuer.example/tenant"],
                "scopes_supported": ["tunnels", "offline_access"],
                "bearer_methods_supported": ["header"],
                "zae_tunnel": {
                    "build": "the-build",
                    "addresses": [
                        "https://abcde12345.execute-api.us-east-1.amazonaws.com",
                        "https://broker.example",
                    ],
                },
            }),
            "{domain}"
        );
    }
}

/// A registration the operator made beforehand is published, and only then.
#[tokio::test]
async fn at_an_outside_issuer_the_client_id_is_published_where_one_is_given() {
    let issuer = OutsideIssuer {
        client_id: Some("a-registration".into()),
        other_scopes: Vec::new(),
        ..gateway::outside()
    };
    let path = "/.well-known/oauth-protected-resource";
    let answer = ask_outside(issuer, "broker.example", path).await;

    assert_eq!(answer.status(), StatusCode::OK);
    let document: Value = serde_json::from_slice(answer.body()).unwrap();
    assert_eq!(document["scopes_supported"], json!(["tunnels"]));
    assert_eq!(document["zae_tunnel"]["client_id"], "a-registration");
}

/// The claim that holds the subject is the broker's alone to read: no client is told
/// it, so the document is the same as where none is named, and says nothing of it at
/// either path (ticket #387).
#[tokio::test]
async fn at_an_outside_issuer_the_document_does_not_say_which_claim_holds_the_subject() {
    for path in [
        "/.well-known/oauth-protected-resource",
        "/.well-known/zae-tunnel",
    ] {
        let named = OutsideIssuer {
            subject_claim: Some("oid".into()),
            ..gateway::outside()
        };
        let answer = ask_outside(named, "broker.example", path).await;
        let unnamed = ask_outside(gateway::outside(), "broker.example", path).await;

        assert_eq!(answer.status(), unnamed.status(), "{path}");
        assert_eq!(answer.body(), unnamed.body(), "{path}");
        let body = String::from_utf8_lossy(answer.body());
        assert!(!body.contains("oid"), "{path}: {body}");
        assert!(!body.contains("claim"), "{path}: {body}");
    }
}

/// Release 0.1.0's document is Cognito's alone, and a client of 0.1.x reads an answer
/// that is no document as a broker it cannot reach (spec #360, decisions 38 and 59).
#[tokio::test]
async fn at_an_outside_issuer_the_old_path_serves_nothing() {
    for domain in [
        "broker.example",
        "abcde12345.execute-api.us-east-1.amazonaws.com",
    ] {
        let answer = ask_outside(gateway::outside(), domain, "/.well-known/zae-tunnel").await;

        assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{domain}");
        let body: Value = serde_json::from_slice(answer.body()).unwrap();
        assert_eq!(body["error"], "not_found", "{domain}");
    }
}

/// The lowest version of a client that the deployment takes is in the document where the
/// operator set one, at either issuer, and nowhere else (spec #360, decisions 3 and 44).
#[tokio::test]
async fn the_standard_path_names_the_lowest_client_version_where_one_is_set() {
    let own_pool = || Issuer::from(gateway::sign_in());
    let outside = || gateway::at(gateway::outside());
    let issuers: [(&str, &dyn Fn() -> Issuer); 2] =
        [("the own pool", &own_pool), ("an outside issuer", &outside)];
    for (which, issuer) in issuers {
        let mut event = gateway::event(
            "a-person",
            "GET",
            "/.well-known/oauth-protected-resource",
            "",
        );
        event["requestContext"]
            .as_object_mut()
            .unwrap()
            .remove("authorizer");
        let request = || request::from_str(&event.to_string()).unwrap();
        let floor = alone::configured(issuer(), |settings| {
            settings.lowest_client_version = Some("0.2.0".into());
        });

        let answer = floor.handle(request()).await;

        assert_eq!(answer.status(), StatusCode::OK, "{which}");
        let document: Value = serde_json::from_slice(answer.body()).unwrap();
        assert_eq!(
            document["zae_tunnel"]["lowest_client_version"], "0.2.0",
            "{which}"
        );

        let none = alone::broker(issuer()).handle(request()).await;
        let document: Value = serde_json::from_slice(none.body()).unwrap();
        let ours = document["zae_tunnel"].as_object().unwrap();
        assert!(
            !ours.contains_key("lowest_client_version"),
            "{which} {ours:?}"
        );
    }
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
        ("GET", "/.well-known/oauth-protected-resource"),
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
        ("POST", "/.well-known/oauth-protected-resource"),
        ("GET", "/.well-known/oauth-protected-resource/"),
        ("GET", "/.well-known/oauth-protected-resource/broker"),
        ("POST", "/.well-known/jwks.json"),
        ("GET", "/check"),
        ("GET", "/sessions"),
        ("POST", "/sessions/"),
    ] {
        let answer = ask(method, path).await;
        assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{method} {path}");
    }
}

/// What the construct refuses at synthesis, the broker refuses as it starts (spec #360,
/// decision 43): a URL that is not `https` or holds credentials, a query or a fragment,
/// an empty scope or client id, and a scope given twice; and an empty name of the claim
/// that holds the subject (ticket #387).
#[test]
fn an_outside_issuer_the_broker_cannot_take_is_refused() {
    let outside = gateway::outside;
    let refused = [
        (
            OutsideIssuer {
                issuer: "http://issuer.example/tenant".into(),
                ..outside()
            },
            r#"issuer takes an https URL with no user, password, query or fragment, not "http://issuer.example/tenant""#,
        ),
        (
            OutsideIssuer {
                issuer: "https://user@issuer.example".into(),
                ..outside()
            },
            "issuer takes",
        ),
        (
            OutsideIssuer {
                issuer: "https://user:secret@issuer.example".into(),
                ..outside()
            },
            "issuer takes",
        ),
        (
            OutsideIssuer {
                issuer: "https://issuer.example/tenant?a=b".into(),
                ..outside()
            },
            "issuer takes",
        ),
        (
            OutsideIssuer {
                issuer: "https://issuer.example/tenant?".into(),
                ..outside()
            },
            "issuer takes",
        ),
        (
            OutsideIssuer {
                issuer: "https://issuer.example/tenant#a".into(),
                ..outside()
            },
            "issuer takes",
        ),
        (
            OutsideIssuer {
                issuer: "https://issuer.example/tenant#".into(),
                ..outside()
            },
            "issuer takes",
        ),
        (
            OutsideIssuer {
                issuer: "issuer.example".into(),
                ..outside()
            },
            "issuer takes",
        ),
        (
            OutsideIssuer {
                issuer: "https://".into(),
                ..outside()
            },
            "issuer takes",
        ),
        (
            OutsideIssuer {
                issuer: "".into(),
                ..outside()
            },
            "issuer takes",
        ),
        (
            OutsideIssuer {
                scope: "".into(),
                ..outside()
            },
            r#"scope takes a scope as RFC 6749 writes one, not """#,
        ),
        (
            OutsideIssuer {
                scope: "two words".into(),
                ..outside()
            },
            "scope takes",
        ),
        (
            OutsideIssuer {
                scope: "a\"quote".into(),
                ..outside()
            },
            "scope takes",
        ),
        (
            OutsideIssuer {
                other_scopes: vec!["".into()],
                ..outside()
            },
            r#"other_scopes takes scopes as RFC 6749 writes them, not """#,
        ),
        (
            OutsideIssuer {
                other_scopes: vec!["offline access".into()],
                ..outside()
            },
            "other_scopes takes",
        ),
        (
            OutsideIssuer {
                other_scopes: vec!["tunnels".into()],
                ..outside()
            },
            r#"the scope "tunnels" is given twice"#,
        ),
        (
            OutsideIssuer {
                other_scopes: vec!["email".into(), "email".into()],
                ..outside()
            },
            r#"the scope "email" is given twice"#,
        ),
        (
            OutsideIssuer {
                client_id: Some("".into()),
                ..outside()
            },
            "client_id takes a client id, not an empty one",
        ),
        (
            OutsideIssuer {
                subject_claim: Some("".into()),
                ..outside()
            },
            "subject_claim takes a claim's name, not an empty one",
        ),
    ];
    // A claim that RFC 7519 registers for the token itself is the same for every person,
    // or differs for each token of one: no owner is named by it.
    let refused = refused.map(|(issuer, message)| (issuer, message.to_string()));
    let refused = refused
        .into_iter()
        .chain(TOKENS_OWN_CLAIMS.into_iter().map(|claim| {
            let issuer = OutsideIssuer {
                subject_claim: Some(claim.into()),
                ..outside()
            };
            let message = format!(
                "subject_claim takes a claim that names a person, not {claim:?}, which RFC 7519 \
             registers for the token itself"
            );
            (issuer, message)
        }));
    for (issuer, message) in refused {
        let case = format!("{issuer:?}");

        let error = Issuer::at(issuer).expect_err(&case);

        assert!(error.starts_with(&message), "{case}: {error}");
    }
    for issuer in [
        "https://issuer.example",
        "https://issuer.example/",
        "https://issuer.example:8443/tenant/v2.0",
        "https://cognito-idp.us-east-1.amazonaws.com/us-east-1_Pool",
    ] {
        let taken = Issuer::at(OutsideIssuer {
            issuer: issuer.into(),
            ..outside()
        });
        assert!(taken.is_ok(), "{issuer}: {taken:?}");
    }
    let taken = Issuer::at(OutsideIssuer {
        other_scopes: Vec::new(),
        client_id: Some("a-registration".into()),
        ..outside()
    });
    assert!(taken.is_ok(), "{taken:?}");
    for claim in ["sub", "oid", "uid"] {
        let taken = Issuer::at(OutsideIssuer {
            subject_claim: Some(claim.into()),
            ..outside()
        });
        assert!(taken.is_ok(), "{claim}: {taken:?}");
    }
}
