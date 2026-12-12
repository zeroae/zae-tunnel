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
use emulator::{Answer, Deployment, NOISE, TUNNEL_X, jwk};
use faults::{Fault, SECRET};
use gateway::{longest_subject, outside, outside_event};
use serde_json::{Value, json};
use zae_tunnel_broker::{LONGEST_SUBJECT, OutsideIssuer};
use zae_tunnel_types::RegistrationCode;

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

/// Alice as the owner of `https://issuer.example/tenant` where the deployment names
/// `oid` as the claim of the subject, worked out apart from the broker as above, with
/// `oid` for `sub`.
const ALICE_BY_OID: &str =
    "user:sha256.5e39070a82f90b82b68540e123b155837ecbc01cf2cd26a41e7c250d4a71b05e";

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

/// The same, with these claims of the token besides `aud`, `iss` and `scope`, each a
/// string, as `lambda_http` takes a claim.
async fn call_with(
    deployment: &Deployment,
    claims: &[(&str, &str)],
    method: &str,
    path: &str,
    body: &Value,
) -> Answer {
    let mut event = outside_event(None, method, path, &body.to_string());
    for (claim, value) in claims {
        event["requestContext"]["authorizer"]["jwt"]["claims"][claim] = json!(value);
    }
    deployment.event(&event).await
}

/// A deployment whose broker takes the subject from another claim than `sub`.
async fn naming(claim: &str) -> Deployment {
    let mut deployment = Deployment::new().await;
    deployment.at(OutsideIssuer {
        subject_claim: Some(claim.into()),
        ..outside()
    });
    deployment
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

/// An operator whose issuer's `sub` does not keep a subject's promises names the claim
/// that does, as Entra's `oid` would be, and the owner is named from it, with the
/// claim's name in the digest (ticket #387, spec #360, decision 6).
#[tokio::test]
async fn with_another_claim_named_the_owner_is_named_from_it_and_the_digest_holds_its_name() {
    let deployment = naming("oid").await;
    let claims = [("sub", "pairwise-for-this-client"), ("oid", ALICE)];

    let body = json!({"name": "home"});
    let answer = call_with(&deployment, &claims, "POST", "/tunnels", &body).await;

    assert_eq!(answer.status, 201, "{answer:?}");
    assert_eq!(tagged_owner(&deployment, "home").await, [ALICE_BY_OID]);
    let items = deployment.items(ALICE_BY_OID).await;
    let kept = items
        .iter()
        .find(|item| item["sk"].as_s().unwrap() == "owner");
    let kept = texts(kept.expect("who the owner is"));
    assert_eq!(kept["issuer"], "https://issuer.example/tenant");
    assert_eq!(kept["claim"], "oid");
    assert_eq!(kept["subject"], ALICE);
    // Neither as `sub` names Alice nor as it names whoever its value is.
    assert_eq!(deployment.items(ALICE_AT_OUTSIDE).await, []);
    let listed = call_with(&deployment, &claims, "GET", "/tunnels", &Value::Null).await;
    assert_eq!(listed.body["tunnels"][0]["name"], "home", "{listed:?}");
    // Another `sub` beside the same `oid` is the same owner.
    let claims = [("sub", "pairwise-for-another-client"), ("oid", ALICE)];
    let listed = call_with(&deployment, &claims, "GET", "/tunnels", &Value::Null).await;
    assert_eq!(listed.body["tunnels"][0]["name"], "home", "{listed:?}");
}

/// A subject that is absent, empty or longer than 255 bytes names nobody (spec #360,
/// decision 6).
#[tokio::test]
async fn at_an_outside_issuer_a_subject_that_names_nobody_signs_nobody_in() {
    let deployment = at_outside().await;
    let longer = "a".repeat(LONGEST_SUBJECT + 1);
    let wider = "é".repeat(LONGEST_SUBJECT / 2 + 1);
    for subject in [None, Some(""), Some(longer.as_str()), Some(wider.as_str())] {
        let body = json!({"name": "home"});
        let answer = call(&deployment, subject, "POST", "/tunnels", &body).await;

        assert_eq!(answer.status, 401, "{subject:?} {answer:?}");
        assert_eq!(answer.body["error"], "sign_in_needed", "{subject:?}");
        let listed = call(&deployment, subject, "GET", "/tunnels", &Value::Null).await;
        assert_eq!(listed.status, 401, "{subject:?} {listed:?}");
    }
    assert_eq!(deployment.activations().await.len(), 0);

    let longest = longest_subject();
    assert_eq!(longest.len(), LONGEST_SUBJECT);
    let body = json!({"name": "home"});
    let answer = call(&deployment, Some(&longest), "POST", "/tunnels", &body).await;
    assert_eq!(answer.status, 201, "{answer:?}");
}

/// With no claim named, or `sub` named, an owner is named as the first release that
/// carries spec #360 names them, so a deployment that sets nothing keeps its owners: at
/// an outside issuer by `sub`, and at the construct's own pool as release 0.1.0 named
/// them (ticket #387).
#[tokio::test]
async fn with_no_claim_named_every_owner_is_named_as_the_first_release_named_them() {
    for claim in [None, Some("sub")] {
        let mut deployment = Deployment::new().await;
        deployment.at(OutsideIssuer {
            subject_claim: claim.map(Into::into),
            ..outside()
        });
        let claims = [("sub", ALICE), ("oid", "somebody-else")];

        let body = json!({"name": "home"});
        let answer = call_with(&deployment, &claims, "POST", "/tunnels", &body).await;

        assert_eq!(answer.status, 201, "{claim:?} {answer:?}");
        assert_eq!(tagged_owner(&deployment, "home").await, [ALICE_AT_OUTSIDE]);
        let items = deployment.items(ALICE_AT_OUTSIDE).await;
        let kept = items
            .iter()
            .find(|item| item["sk"].as_s().unwrap() == "owner");
        assert_eq!(texts(kept.expect("who the owner is"))["claim"], "sub");
    }

    let deployment = Deployment::new().await;
    let body = json!({"name": "home"});
    let answer = deployment.call(ALICE, "POST", "/tunnels", &body).await;
    assert_eq!(answer.status, 201, "{answer:?}");
    assert_eq!(tagged_owner(&deployment, "home").await, ["user:alice"]);
}

/// Where another claim is named, a token is somebody's by that claim alone: one whose
/// named claim is absent, empty or longer than 255 bytes signs nobody in, whatever its
/// `sub` holds (ticket #387).
#[tokio::test]
async fn with_another_claim_named_a_token_whose_claim_names_nobody_signs_nobody_in() {
    let deployment = naming("oid").await;
    let longer = "a".repeat(LONGEST_SUBJECT + 1);
    let wider = "é".repeat(LONGEST_SUBJECT / 2 + 1);
    for subject in [None, Some(""), Some(longer.as_str()), Some(wider.as_str())] {
        let mut claims = vec![("sub", ALICE)];
        claims.extend(subject.map(|subject| ("oid", subject)));
        let body = json!({"name": "home"});
        let answer = call_with(&deployment, &claims, "POST", "/tunnels", &body).await;

        assert_eq!(answer.status, 401, "{subject:?} {answer:?}");
        assert_eq!(answer.body["error"], "sign_in_needed", "{subject:?}");
        let listed = call_with(&deployment, &claims, "GET", "/tunnels", &Value::Null).await;
        assert_eq!(listed.status, 401, "{subject:?} {listed:?}");
    }
    assert_eq!(deployment.activations().await.len(), 0);
    assert_eq!(deployment.items(ALICE_AT_OUTSIDE).await, []);

    let longest = longest_subject();
    let claims = [("oid", longest.as_str())];
    let body = json!({"name": "home"});
    let answer = call_with(&deployment, &claims, "POST", "/tunnels", &body).await;
    assert_eq!(answer.status, 201, "{answer:?}");
}

/// `lambda_http` takes each claim of an event as a string: an event with a claim that is
/// not one is no request at all, so the broker is never handed a subject that is not a
/// string, and serves nobody by it, whichever claim holds the subject (ticket #387).
/// What API Gateway hands on for a claim that is not a string in the token is not
/// measured; where it is text, the broker takes that text as the subject.
#[test]
fn a_subject_that_is_not_a_string_is_no_request_the_broker_is_handed() {
    for claim in ["sub", "oid"] {
        for subject in [
            json!(7),
            json!(["alice"]),
            json!({"id": "alice"}),
            json!(null),
            json!(true),
        ] {
            let mut event = outside_event(Some(ALICE), "GET", "/tunnels", "");
            event["requestContext"]["authorizer"]["jwt"]["claims"][claim] = subject.clone();

            let request = lambda_http::request::from_str(&event.to_string());

            assert!(request.is_err(), "{claim} {subject}");
        }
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

/// An issuer's URL at AWS's own hostname for its API, as the construct's test of an
/// upgrade makes it for an API of id `a1b2c3d4e5` (`packages/zae-tunnel-cdk/test/
/// issuer.test.mjs`), and the URL another API would have.
const ISSUER_API: &str = "https://a1b2c3d4e5.execute-api.us-east-1.amazonaws.com";
const ANOTHER_API: &str = "https://f6g7h8i9j0.execute-api.us-east-1.amazonaws.com";

/// Alice as the owner of `ISSUER_API`, worked out apart from the broker as
/// `ALICE_AT_OUTSIDE` is, without its `user:`, which the deployment's helpers put in.
const ALICE_AT_ISSUER_API: &str =
    "sha256.6add47e4e2437ccc532d8a9dc6a4ff8d9bc323cc848c0103b3f4d92ae77265d9";

/// A call of Alice's with a token of the issuer at `url`.
async fn alice_at(
    deployment: &Deployment,
    url: &str,
    method: &str,
    path: &str,
    body: &Value,
) -> Answer {
    let claims = [("iss", url), ("sub", ALICE)];
    call_with(deployment, &claims, method, path, body).await
}

/// A start of a session to a service of Alice's tunnel `home`.
fn start_home() -> Value {
    json!({
        "tunnel": "home",
        "service": "web",
        "client_key": jwk("hSDwCYkwp1R0i33ctD73Wg2_Og0mOBr066SpjqqbTmo"),
        "protocols": [NOISE],
    })
}

/// Across an upgrade that keeps the API that owns the issuer's URL, the broker is
/// deployed again with that URL, names the same subject the same owner, and that owner
/// reaches the tunnel they registered before it. At the URL a new API would have, the
/// same person is another owner, whose tunnel it is not (ticket #370, spec #360, decision
/// 35).
#[tokio::test]
async fn after_an_upgrade_at_the_issuers_url_as_it_was_the_owner_reaches_their_tunnel_and_at_another_it_is_nobodys()
 {
    let mut deployment = Deployment::new().await;
    let issuer = OutsideIssuer {
        issuer: ISSUER_API.into(),
        ..outside()
    };
    deployment.at(issuer.clone());
    let body = json!({"name": "home"});
    let asked = alice_at(&deployment, ISSUER_API, "POST", "/tunnels", &body).await;
    assert_eq!(asked.status, 201, "{asked:?}");
    let code: RegistrationCode = asked.body["code"].as_str().unwrap().parse().unwrap();
    let node = deployment.node().await;
    deployment.register(&code, ALICE_AT_ISSUER_API).await;
    let kept = AttributeValue::S(node);
    deployment
        .change(&code, ALICE_AT_ISSUER_API, "kept", kept)
        .await;
    let key = serde_dynamo::to_attribute_value(jwk(TUNNEL_X)).unwrap();
    deployment
        .change(&code, ALICE_AT_ISSUER_API, "public_key", key)
        .await;
    deployment
        .report_protocols(&code, ALICE_AT_ISSUER_API, &[NOISE])
        .await;

    deployment.at(issuer);

    let started = alice_at(&deployment, ISSUER_API, "POST", "/sessions", &start_home()).await;
    assert_eq!(started.status, 201, "{started:?}");

    deployment.at(OutsideIssuer {
        issuer: ANOTHER_API.into(),
        ..outside()
    });

    let refused = alice_at(&deployment, ANOTHER_API, "POST", "/sessions", &start_home()).await;
    assert_eq!(refused.status, 404, "{refused:?}");
    // The one answer for a tunnel that is not there and one that is somebody else's.
    assert_eq!(refused.body["error"], "no_such_service");
}
