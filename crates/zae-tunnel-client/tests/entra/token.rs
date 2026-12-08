//! The native code exchange and renewal against a loopback token endpoint and signing key.
use super::*;
use axum::{
    Router,
    routing::{get, post},
};
use jsonwebtoken::{EncodingKey, Header, jwk::Jwk};
use std::{collections::HashMap, time::UNIX_EPOCH};

#[tokio::test]
async fn exchanges_and_renews_only_for_the_registered_entra_api() {
    let entra: Entra = serde_json::from_value(json!({
        "tenant_id": "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
        "api_id": "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb",
        "client_id": "cccccccc-cccc-cccc-cccc-cccccccccccc",
    }))
    .unwrap();
    let expires = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 3600;
    let claims = json!({"iss": entra.issuer(), "ver": "2.0", "tid": entra.tenant_id,
        "aud": entra.api_id, "azp": entra.client_id, "scp": "broker.broker.example", "exp": expires,
        "oid": "dddddddd-dddd-dddd-dddd-dddddddddddd"});
    let key = EncodingKey::from_rsa_der(include_bytes!("../stand_in/pool-key.der"));
    let mut jwk = Jwk::from_encoding_key(&key, Algorithm::RS256).unwrap();
    jwk.common.key_id = Some("signer".into());
    let header = Header {
        kid: jwk.common.key_id.clone(),
        ..Header::new(Algorithm::RS256)
    };
    let sign = |claims: &Value| jsonwebtoken::encode(&header, claims, &key).unwrap();
    let access = sign(&claims);
    let id = sign(&json!({"iss": entra.issuer(), "aud": entra.client_id, "exp": expires}));
    let token = json!({"token_type": "Bearer", "access_token": access, "id_token": id,
        "scope": entra.scope("https://broker.example"), "refresh_token": "refresh", "expires_in": 3600});
    let (forms, mut received) = tokio::sync::mpsc::channel(2);
    let routes = Router::new()
        .route(
            "/token",
            post(move |body: String| {
                let form: HashMap<String, String> = form_urlencoded::parse(body.as_bytes())
                    .into_owned()
                    .collect();
                let forms = forms.clone();
                let token = token.clone();
                async move {
                    forms.send(form).await.unwrap();
                    (
                        [(header::CONTENT_TYPE, "application/json")],
                        token.to_string(),
                    )
                }
            }),
        )
        .route(
            "/keys",
            get(move || async move { json!({"keys":[jwk]}).to_string() }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    let task = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    let server = Server {
        broker: "https://broker.example".into(),
        issuer: entra.issuer(),
        scope: entra.scope("https://broker.example"),
        client_id: entra.client_id.to_string(),
        entra: Some(entra.clone()),
        oidc: None,
        authorization_endpoint: url.join("authorize").unwrap(),
        token_endpoint: url.join("token").unwrap(),
        jwks_uri: url.join("keys").unwrap(),
        signed_out: vec![],
        addresses: vec![],
        revocation_endpoint: None,
        logout_endpoint: None,
    };
    let http = Http::new().unwrap();
    let redirect = Url::parse("http://localhost:12345/entra/callback").unwrap();
    let (_, _, verifier) = server.authorize(&redirect);
    let proof = verifier.secret().clone();
    let tokens = server
        .exchange(&http, "code".into(), &redirect, verifier)
        .await
        .unwrap();
    let form = received.recv().await.unwrap();
    assert_eq!(form["grant_type"], "authorization_code");
    assert_eq!(form["code_verifier"], proof);
    assert_eq!(form["redirect_uri"], redirect.as_str());
    assert_eq!(form["client_id"], server.client_id);
    assert!(!form.contains_key("client_secret"));
    assert_eq!(
        form["scope"],
        format!(
            "{} openid profile offline_access",
            entra.scope("https://broker.example")
        )
    );
    server.check(&http, &tokens).await.unwrap();
    let mut renewed = server
        .refresh(&http, tokens.refresh.unwrap())
        .await
        .unwrap();
    let form = received.recv().await.unwrap();
    assert_eq!(form["grant_type"], "refresh_token");
    assert_eq!(form["refresh_token"], "refresh");
    assert_eq!(
        form["scope"],
        format!(
            "{} openid profile offline_access",
            entra.scope("https://broker.example")
        )
    );
    server.check(&http, &renewed).await.unwrap();
    renewed.access = AccessToken::new(&id);
    assert!(server.check(&http, &renewed).await.is_err());
    let mut other = claims;
    other["aud"] = json!(entra.client_id);
    renewed.access = AccessToken::new(sign(&other));
    assert!(server.check(&http, &renewed).await.is_err());
    task.abort();
}
