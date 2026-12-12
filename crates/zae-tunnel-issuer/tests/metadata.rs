//! What the issuer says of itself before anything else of a deployment exists: its
//! metadata at both standard paths, and its keys. Run against AWS's emulator.
#![cfg(target_os = "linux")]

mod world;

use reqwest::StatusCode;
use serde_json::{Value, json};
use world::Running;

/// The document the issuer serves: only what it serves (spec #360, decision 16). It takes
/// a client document and offers no registration endpoint (decisions 27 and 33).
fn served(issuer: &str) -> Value {
    json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/authorize"),
        "token_endpoint": format!("{issuer}/token"),
        "jwks_uri": format!("{issuer}/jwks"),
        "revocation_endpoint": format!("{issuer}/revoke"),
        "scopes_supported": ["tunnels"],
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "token_endpoint_auth_methods_supported": ["none"],
        "code_challenge_methods_supported": ["S256"],
        "authorization_response_iss_parameter_supported": true,
        "client_id_metadata_document_supported": true,
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn both_metadata_paths_answer_with_the_same_document_which_says_only_what_the_issuer_serves()
{
    let issuer = Running::start().await;
    let mut documents = Vec::new();
    for path in [
        "/.well-known/oauth-authorization-server",
        "/.well-known/openid-configuration",
    ] {
        let answer = issuer.get(path).await;
        assert_eq!(answer.status(), StatusCode::OK, "{path}");
        let kind = answer.headers()["content-type"]
            .to_str()
            .unwrap()
            .to_owned();
        assert_eq!(kind, "application/json", "{path}");
        let document: Value = answer.json().await.unwrap();
        println!("{path}: {document:#}");
        documents.push(document);
    }
    assert_eq!(documents[0], documents[1]);
    assert_eq!(documents[0], served(&issuer.address));
}

/// A JWT of `claims`, signed RS256 by the KMS key itself, apart from the issuer.
async fn signed_by_kms(issuer: &Running, claims: &Value) -> String {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let header = json!({"alg": "RS256", "typ": "JWT", "kid": issuer.token_key});
    let part = |json: &Value| URL_SAFE_NO_PAD.encode(json.to_string());
    let input = format!("{}.{}", part(&header), part(claims));
    let kms = aws_sdk_kms::Client::new(&issuer.emulator.config);
    let signed = kms
        .sign()
        .key_id(&issuer.token_key)
        .message(aws_sdk_kms::primitives::Blob::new(input.as_bytes()))
        .message_type(aws_sdk_kms::types::MessageType::Raw)
        .signing_algorithm(aws_sdk_kms::types::SigningAlgorithmSpec::RsassaPkcs1V15Sha256)
        .send()
        .await
        .unwrap();
    let signature = signed.signature.unwrap().into_inner();
    format!("{input}.{}", URL_SAFE_NO_PAD.encode(signature))
}

#[tokio::test(flavor = "multi_thread")]
async fn the_keys_are_the_public_half_of_the_kms_key_that_signs_rs256() {
    let issuer = Running::start().await;
    let answer = issuer.get("/jwks").await;
    assert_eq!(answer.status(), StatusCode::OK);
    let keys: Value = answer.json().await.unwrap();
    println!("/jwks: {keys:#}");
    let keys = keys["keys"].as_array().expect("a key set");
    assert_eq!(keys.len(), 1);
    let key = &keys[0];
    assert_eq!(key["kty"], "RSA");
    assert_eq!(key["kid"], issuer.token_key);

    // What the key in KMS signs, the published key verifies, and nothing else.
    let claims = json!({"iss": issuer.address, "sub": "a-test", "exp": 4102444800u64});
    let token = signed_by_kms(&issuer, &claims).await;
    let public = jsonwebtoken::DecodingKey::from_rsa_components(
        key["n"].as_str().unwrap(),
        key["e"].as_str().unwrap(),
    )
    .unwrap();
    let mut validation = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::RS256);
    validation.set_required_spec_claims(&["exp"]);
    let verified = jsonwebtoken::decode::<Value>(&token, &public, &validation);
    assert_eq!(verified.unwrap().claims, claims);
    let (signed, _) = token.rsplit_once('.').unwrap();
    let forged = format!("{signed}.{}", "A".repeat(342));
    assert!(jsonwebtoken::decode::<Value>(&forged, &public, &validation).is_err());
}
