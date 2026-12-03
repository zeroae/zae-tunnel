//! Checking a mapping and starting a session: the handler, with its AWS clients pointed
//! at AWS's emulator.
#![cfg(target_os = "linux")]
// The other tests' helpers, each of which uses a part of them.
#![allow(dead_code)]

mod emulator;
mod faults;
mod gateway;

use std::time::Duration;

use emulator::{Answer, Deployment};
use faults::{Fault, SECRET};
use gateway::event;
use serde_json::{Value, json};

/// The life of a registration code here.
const LIFE: Duration = Duration::from_secs(600);

/// Two people, by their Cognito user ids.
const ALICE: &str = "11111111-2222-3333-4444-555555555555";
const BOB: &str = "66666666-7777-8888-9999-000000000000";

async fn check(deployment: &Deployment, person: &str, tunnel: &str, mapping: &str) -> Answer {
    let target = json!({"tunnel": tunnel, "mapping": mapping});
    deployment.call(person, "POST", "/check", &target).await
}

/// What there is of sessions: those that AWS has, and the records of a person's.
async fn sessions(deployment: &Deployment, person: &str) -> (usize, usize) {
    let active = deployment.active_sessions().await.len();
    (active, deployment.session_records(person).await.len())
}

#[tokio::test]
async fn the_check_says_yes_to_a_mapping_of_the_callers_own_tunnel_and_starts_nothing() {
    let deployment = Deployment::new().await;
    let code = deployment.code(ALICE, "home").await;
    deployment.register(&code, ALICE).await;

    let answer = check(&deployment, ALICE, "home", "web").await;

    assert_eq!(answer.status, 200, "{answer:?}");
    assert_eq!(answer.body, json!({"tunnel": "home", "mapping": "web"}));
    assert_eq!(sessions(&deployment, ALICE).await, (0, 0));
}

/// A tunnel of Bob's, and of Alice's: one with a mapping, one whose code is not used yet,
/// and one whose code ran out. Returns what Alice has no mapping of.
async fn nothing_of_alices(deployment: &Deployment) -> [(&'static str, &'static str); 6] {
    deployment.code(ALICE, "ran-out").await;
    deployment.clock.advance(LIFE);
    deployment.code(ALICE, "waiting").await;
    let own = deployment.code(ALICE, "home").await;
    deployment.register(&own, ALICE).await;
    let bobs = deployment.code(BOB, "office").await;
    deployment.register(&bobs, BOB).await;
    [
        ("nowhere", "web"),
        // Bob's.
        ("office", "web"),
        ("home", "ssh"),
        ("home", ""),
        ("waiting", "web"),
        ("ran-out", "web"),
    ]
}

#[tokio::test]
async fn the_check_refuses_what_is_not_there_and_what_is_someone_elses_with_one_answer() {
    let deployment = Deployment::new().await;

    let mut refused = Vec::new();
    for (tunnel, mapping) in nothing_of_alices(&deployment).await {
        refused.push(check(&deployment, ALICE, tunnel, mapping).await);
    }

    for answer in &refused {
        assert_eq!(answer.status, 404, "{answer:?}");
        assert_eq!(answer.body["error"], "no_such_mapping");
        // In every header too.
        assert_eq!(answer, &refused[0]);
    }
    let told = refused[0].body.to_string();
    assert!(!told.contains("office") && !told.contains("home"), "{told}");
    // They are there for who has them.
    assert_eq!(check(&deployment, BOB, "office", "web").await.status, 200);
    assert_eq!(check(&deployment, ALICE, "home", "web").await.status, 200);
}

#[tokio::test]
async fn a_check_that_is_not_one_is_refused_with_the_reason() {
    let deployment = Deployment::new().await;
    for (body, reason) in [
        ("", "EOF"),
        (r#"["home","web"]"#, "expected a map"),
        ("{}", "`tunnel`"),
        (r#"{"tunnel":"home"}"#, "`mapping`"),
        (r#"{"tunnel":"home","mapping":1}"#, "expected a string"),
        (r#"{"tunnel":"Home","mapping":"web"}"#, "lower case letters"),
        (&json!({"tunnel": "home", "mapping": "a".repeat(5000)}).to_string(), "4096 bytes"),
    ] {
        let answer = deployment.event(&event(ALICE, "POST", "/check", body)).await;
        assert_eq!(answer.status, 400, "{body:.40} {answer:?}");
        assert_eq!(answer.body["error"], "invalid_request");
        let message = answer.body["message"].as_str().unwrap();
        assert!(message.contains(reason), "{body:.40} {message}");
    }
}

/// Asks for the key set, with no token.
async fn ask_keys(deployment: &Deployment) -> Answer {
    deployment.open("GET", "/.well-known/jwks.json").await
}

/// The ids of the keys the broker serves.
async fn key_ids(deployment: &Deployment) -> Vec<String> {
    let answer = ask_keys(deployment).await;
    assert_eq!(answer.status, 200, "{answer:?}");
    let keys = answer.body["keys"].as_array().unwrap();
    let ids = keys.iter().map(|key| key["kid"].as_str().unwrap().into());
    ids.collect()
}

#[tokio::test]
async fn the_key_set_is_served_with_no_token_and_names_each_key_by_an_id_that_stays() {
    let mut deployment = Deployment::new().await;

    let answer = ask_keys(&deployment).await;

    assert_eq!(answer.status, 200, "{answer:?}");
    assert_eq!(answer.headers["content-type"], "application/jwk-set+json");
    assert_eq!(answer.headers["cache-control"], "public, max-age=300");
    let keys = answer.body["keys"].as_array().unwrap();
    assert_eq!(keys.len(), 1, "{answer:?}");
    for (member, value) in [("kty", "EC"), ("crv", "P-256"), ("alg", "ES256"), ("use", "sig")] {
        assert_eq!(keys[0][member], value);
    }
    let [first] = &key_ids(&deployment).await[..] else {
        panic!("not one key");
    };
    // The id is the key's own, and says nothing of the account.
    assert!(!answer.body.to_string().contains(&deployment.settings.grant_keys[0]));

    // Another process of the broker, with one key more.
    deployment.add_grant_key().await;
    let ids = key_ids(&deployment).await;
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
    assert_eq!(&ids[1], first);
}

#[tokio::test]
async fn the_key_set_is_whole_or_not_there_and_asks_aws_for_each_key_once() {
    let mut deployment = Deployment::new().await;
    deployment.add_grant_key().await;
    for fault in [Fault::Refused, Fault::Lost] {
        deployment.faults.set("GetPublicKey", fault);
        let answer = ask_keys(&deployment).await;
        assert_eq!(answer.status, 503, "{answer:?}");
        assert_eq!(answer.body["error"], "unavailable");
        for internal in SECRET.split(", ").chain(["GetPublicKey", "Exception"]) {
            assert!(!answer.body.to_string().contains(internal), "{answer:?}");
        }
        assert_eq!(answer.headers.get("cache-control"), None);
    }

    deployment.faults.clear();
    let ids = key_ids(&deployment).await;
    deployment.faults.set("GetPublicKey", Fault::Refused);
    assert_eq!(key_ids(&deployment).await, ids);
}
