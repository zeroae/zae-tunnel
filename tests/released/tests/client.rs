//! A client of release 0.1.1 signs in by the document the broker serves at release
//! 0.1.0's path (spec #360, decisions 38 and 58).
//!
//! The client is release 0.1.1's `zae-tunnel-client`, as crates.io has it. The user
//! pool is the client crate's own stand-in for one, and the document is the broker's.

#[path = "../../../crates/zae-tunnel-broker/tests/alone/mod.rs"]
mod alone;
#[path = "../../../crates/zae-tunnel-broker/tests/gateway/mod.rs"]
mod gateway;
#[path = "../../../crates/zae-tunnel-client/tests/stand_in/mod.rs"]
mod stand_in;

use std::time::Duration;

use lambda_http::{http::StatusCode, request};
use serde_json::{Value, json};
use stand_in::{CLIENT_ID, Deployment, get, sign_in_at};
use tempfile::TempDir;
use tokio::{sync::oneshot, time::timeout};
use zae_tunnel_broker::{Broker, SignIn as Settings};
use zae_tunnel_client_0_1::SignIn;

/// What the broker serves at a path with no token, asked at a host.
async fn served(broker: &Broker, host: &str, path: &str) -> Value {
    let mut event = gateway::event("nobody", "GET", path, "");
    event["headers"]["host"] = json!(host);
    let context = event["requestContext"].as_object_mut().unwrap();
    context.remove("authorizer");
    context.insert("domainName".into(), json!(host));
    let answer = broker
        .handle(request::from_str(&event.to_string()).unwrap())
        .await;
    assert_eq!(answer.status(), StatusCode::OK, "{path}");
    serde_json::from_slice(answer.body()).unwrap()
}

#[tokio::test]
async fn a_client_of_release_0_1_1_signs_in_by_the_document_at_the_old_path() {
    let deployment = Deployment::start().await;
    let url = deployment.url.clone();
    let host = url.strip_prefix("http://").unwrap();
    // API Gateway answers in `https` alone, so that is the broker's own address.
    let address = format!("https://{host}");
    let signed_out = deployment.state().document["post_logout_redirect_uris"].clone();
    // The user pool is the stand-in's, at its own address.
    let broker = alone::broker(Settings {
        issuer: format!("{url}/us-east-1_Pool"),
        address: url.clone(),
        client_id: CLIENT_ID.into(),
        addresses: vec![address.clone()],
        scope: "broker".into(),
        signed_out: serde_json::from_value(signed_out).unwrap(),
    });
    let document = served(&broker, host, "/.well-known/zae-tunnel").await;
    {
        let mut state = deployment.state();
        state.document = document;
        // The resource server is the broker's own address. The client asks for its
        // token as the broker's URL it was given, which on this machine is `http`.
        state.resource_servers = vec![address];
        state.refuses_targets = false;
    }
    let folder = TempDir::new().unwrap();
    let sign_in = SignIn::new(&url, folder.path().join("sign-in")).unwrap();

    let (open, opened) = oneshot::channel::<String>();
    // Nothing is opened where the client refuses the document.
    let browser = async {
        let address = opened.await.ok()?;
        Some(get(&sign_in_at(&address).await).await)
    };
    let opens = |address: &str| open.send(address.to_owned()).unwrap();
    let both = async { tokio::join!(sign_in.sign_in(opens), browser) };
    let (signed_in, page) = timeout(Duration::from_secs(20), both).await.unwrap();

    signed_in.unwrap();
    let page = page.unwrap();
    assert_eq!(page.status, 200, "{page:?}");
    let token = sign_in.access_token().await.unwrap();
    assert!(!token.secret().is_empty());
}
