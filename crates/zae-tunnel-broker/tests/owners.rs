//! Whom a token names as an owner, at the deployment's own pool and at an issuer outside
//! it: the handler, with its AWS clients pointed at AWS's emulator.
#![cfg(target_os = "linux")]

mod emulator;
#[allow(dead_code)]
mod faults;
mod gateway;

use std::{
    collections::{BTreeMap, HashMap},
    time::Duration,
};

use aws_sdk_dynamodb::types::AttributeValue;
use emulator::{Answer, Deployment};
use faults::{Fault, SECRET};
use gateway::{outside, outside_event};
use serde_json::{Value, json};
use zae_tunnel_broker::OutsideIssuer;

/// The life of a registration code here.
const LIFE: Duration = Duration::from_secs(600);

/// A person, by their subject at an issuer.
const ALICE: &str = "alice";

/// Alice as the owner of `https://issuer.example/tenant`, worked out apart from the
/// broker: SHA-256 of each of the issuer, `sub` and `alice`, each after its length in 8
/// bytes, high byte first (spec #360, decision 6).
const ALICE_AT_OUTSIDE: &str =
    "user:sha256.f2ed714c2417a1894f4a6c47248d7d6a10827d0cb5668762cededbd1134fa352";

/// The same at `https://other.example`.
const ALICE_AT_OTHER: &str =
    "user:sha256.721d762aae58c5e8b67aa5628623640626acddf766d1d677db1c6e0d724e2a15";

/// A person's call, as API Gateway passes it on at a broker at an outside issuer.
async fn call(
    deployment: &Deployment,
    subject: Option<&str>,
    method: &str,
    path: &str,
    body: &Value,
) -> Answer {
    let event = outside_event(subject, method, path, &body.to_string());
    deployment.event(&event).await
}

/// A deployment whose broker takes the tokens of an issuer outside it.
async fn at_outside() -> Deployment {
    let mut deployment = Deployment::new().await;
    deployment.at(outside());
    deployment
}

/// The owner that the activation of a registration code is tagged with.
async fn tagged_owner(deployment: &Deployment, tunnel: &str) -> Vec<String> {
    let activations = deployment.activations().await;
    let tags = activations.iter().filter_map(|activation| {
        let tags = activation.tags();
        let named = tags
            .iter()
            .any(|tag| tag.key() == "zae-tunnel-tunnel" && tag.value() == tunnel);
        let owner = tags.iter().find(|tag| tag.key() == "zae-tunnel-owner");
        owner.filter(|_| named).map(|tag| tag.value().to_owned())
    });
    tags.collect()
}

/// The sort keys of an owner's items.
async fn sort_keys(deployment: &Deployment, owner: &str) -> Vec<String> {
    let items = deployment.items(owner).await;
    let keys = items.iter().map(|item| item["sk"].as_s().unwrap().clone());
    keys.collect()
}

#[tokio::test]
async fn at_an_outside_issuer_an_owner_is_named_by_a_digest_of_the_issuer_the_claim_and_the_subject()
 {
    let deployment = at_outside().await;

    let body = json!({"name": "home"});
    let answer = call(&deployment, Some(ALICE), "POST", "/tunnels", &body).await;

    assert_eq!(answer.status, 201, "{answer:?}");
    assert_eq!(tagged_owner(&deployment, "home").await, [ALICE_AT_OUTSIDE]);
    assert!(
        sort_keys(&deployment, ALICE_AT_OUTSIDE)
            .await
            .contains(&"tunnel#home".to_owned())
    );
    // Not as the deployment's own pool names a person.
    assert_eq!(deployment.items(&format!("user:{ALICE}")).await, []);
    let listed = call(&deployment, Some(ALICE), "GET", "/tunnels", &Value::Null).await;
    assert_eq!(listed.body["tunnels"][0]["name"], "home", "{listed:?}");
}

/// One subject is one owner at one issuer: the same at another is somebody else, and
/// so is the same at the deployment's own pool (spec #360, decisions 6 and 8).
#[tokio::test]
async fn the_same_subject_at_another_issuer_is_another_owner() {
    let mut deployment = at_outside().await;
    let body = json!({"name": "home"});
    let answer = call(&deployment, Some(ALICE), "POST", "/tunnels", &body).await;
    assert_eq!(answer.status, 201, "{answer:?}");

    deployment.at(OutsideIssuer {
        issuer: "https://other.example".into(),
        ..outside()
    });

    let listed = call(&deployment, Some(ALICE), "GET", "/tunnels", &Value::Null).await;
    assert_eq!(listed.status, 200, "{listed:?}");
    assert_eq!(listed.body["tunnels"], json!([]));
    // The name is free to this owner.
    let answer = call(&deployment, Some(ALICE), "POST", "/tunnels", &body).await;
    assert_eq!(answer.status, 201, "{answer:?}");
    let mut owners = tagged_owner(&deployment, "home").await;
    owners.sort();
    assert_eq!(owners, [ALICE_AT_OTHER, ALICE_AT_OUTSIDE]);
}

/// A subject that is absent, empty or longer than 255 bytes names nobody (spec #360,
/// decision 6).
#[tokio::test]
async fn at_an_outside_issuer_a_subject_that_names_nobody_signs_nobody_in() {
    let deployment = at_outside().await;
    let longer = "a".repeat(256);
    let wider = "é".repeat(128);
    for subject in [None, Some(""), Some(longer.as_str()), Some(wider.as_str())] {
        let body = json!({"name": "home"});
        let answer = call(&deployment, subject, "POST", "/tunnels", &body).await;

        assert_eq!(answer.status, 401, "{subject:?} {answer:?}");
        assert_eq!(answer.body["error"], "sign_in_needed", "{subject:?}");
        let listed = call(&deployment, subject, "GET", "/tunnels", &Value::Null).await;
        assert_eq!(listed.status, 401, "{subject:?} {listed:?}");
    }
    assert_eq!(deployment.activations().await.len(), 0);

    let longest = format!("{}a", "é".repeat(127));
    assert_eq!(longest.len(), 255);
    let body = json!({"name": "home"});
    let answer = call(&deployment, Some(&longest), "POST", "/tunnels", &body).await;
    assert_eq!(answer.status, 201, "{answer:?}");
}

/// API Gateway hands the broker each claim as a string, whatever the token holds. An
/// event with a claim that is not one is no request at all, so the broker is never
/// handed a subject that is not a string, and serves nobody by it.
#[test]
fn a_subject_that_is_not_a_string_is_no_request_the_broker_is_handed() {
    for subject in [
        json!(7),
        json!(["alice"]),
        json!({"id": "alice"}),
        json!(null),
        json!(true),
    ] {
        let mut event = outside_event(Some(ALICE), "GET", "/tunnels", "");
        event["requestContext"]["authorizer"]["jwt"]["claims"]["sub"] = subject.clone();

        let request = lambda_http::request::from_str(&event.to_string());

        assert!(request.is_err(), "{subject}");
    }
}

/// Each attribute of an item that is text, by its name.
fn texts(item: &HashMap<String, AttributeValue>) -> BTreeMap<&str, &str> {
    let texts = item
        .iter()
        .filter_map(|(name, value)| Some((name.as_str(), value.as_s().ok()?.as_str())));
    texts.collect()
}

/// The owner's name is a digest, which says nothing of whom it names, so the table keeps
/// that beside it, in the clear, from the first call of theirs that the broker serves
/// (spec #360, decision 7).
#[tokio::test]
async fn the_first_time_the_broker_sees_an_owner_it_keeps_who_they_are_in_the_clear() {
    let mut deployment = at_outside().await;

    let listed = call(&deployment, Some(ALICE), "GET", "/tunnels", &Value::Null).await;

    assert_eq!(listed.status, 200, "{listed:?}");
    let items = deployment.items(ALICE_AT_OUTSIDE).await;
    assert_eq!(items.len(), 1, "{items:?}");
    let partition = format!("owner#{ALICE_AT_OUTSIDE}");
    let first = items[0].clone();
    assert_eq!(
        texts(&first),
        BTreeMap::from([
            ("pk", partition.as_str()),
            ("sk", "owner"),
            ("issuer", "https://issuer.example/tenant"),
            ("claim", "sub"),
            ("subject", ALICE),
            // Kept for good: DynamoDB removes no item whose `kept` is no time.
            ("kept", "owner"),
        ])
    );
    assert_eq!(first.len(), 6, "{first:?}");

    // Once only, by this broker and by another of the same deployment.
    let body = json!({"name": "home"});
    let answer = call(&deployment, Some(ALICE), "POST", "/tunnels", &body).await;
    assert_eq!(answer.status, 201, "{answer:?}");
    deployment.at(outside());
    let listed = call(&deployment, Some(ALICE), "GET", "/tunnels", &Value::Null).await;
    assert_eq!(listed.status, 200, "{listed:?}");
    let items = deployment.items(ALICE_AT_OUTSIDE).await;
    let owners: Vec<_> = items
        .iter()
        .filter(|item| item["sk"].as_s().unwrap() == "owner")
        .collect();
    assert_eq!(owners, [&first]);
}

/// At the deployment's own pool the owner's name is the subject itself, and release
/// 0.1.0's records are all there is (spec #360, decision 58).
#[tokio::test]
async fn at_the_own_pool_the_broker_keeps_nothing_more_of_an_owner() {
    let deployment = Deployment::new().await;

    let listed = deployment
        .call(ALICE, "GET", "/tunnels", &Value::Null)
        .await;

    assert_eq!(listed.status, 200, "{listed:?}");
    assert_eq!(deployment.items(&format!("user:{ALICE}")).await, []);
}

/// No owner acts before the table holds who they are: a call whose write of it fails is
/// `unavailable`, and the next one writes it.
#[tokio::test]
async fn a_call_whose_owner_cannot_be_kept_is_unavailable() {
    let deployment = at_outside().await;
    deployment.faults.set("PutItem", Fault::Refused);

    let body = json!({"name": "home"});
    let answer = call(&deployment, Some(ALICE), "POST", "/tunnels", &body).await;

    assert_eq!(answer.status, 503, "{answer:?}");
    assert_eq!(answer.body["error"], "unavailable");
    assert!(!answer.body.to_string().contains(SECRET), "{answer:?}");
    assert_eq!(deployment.items(ALICE_AT_OUTSIDE).await, []);
    assert_eq!(deployment.activations().await.len(), 0);

    deployment.faults.clear();
    let answer = call(&deployment, Some(ALICE), "POST", "/tunnels", &body).await;
    assert_eq!(answer.status, 201, "{answer:?}");
    assert!(
        sort_keys(&deployment, ALICE_AT_OUTSIDE)
            .await
            .contains(&"owner".to_owned())
    );
}
