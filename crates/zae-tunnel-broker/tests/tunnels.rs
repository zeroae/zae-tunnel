//! Registering and listing tunnels: the handler, with its AWS clients pointed at
//! AWS's emulator.
#![cfg(target_os = "linux")]

mod emulator;
mod faults;
mod gateway;

use std::time::{Duration, SystemTime};

use aws_sdk_ssm::primitives::DateTime;
use emulator::Deployment;
use faults::{Fault, SECRET};
use gateway::event;
use serde_json::{Value, json};

/// The life of a registration code here.
const LIFE: Duration = Duration::from_secs(600);

/// Two people, by their Cognito user ids.
const ALICE: &str = "11111111-2222-3333-4444-555555555555";
const BOB: &str = "66666666-7777-8888-9999-000000000000";

#[tokio::test]
async fn a_registration_code_is_an_activation_for_one_machine_that_expires_in_minutes() {
    let deployment = Deployment::new().await;
    let asked = SystemTime::now();

    let answer = deployment.ask(ALICE, "home").await;

    assert_eq!(answer.status, 201, "{answer:?}");
    assert_eq!(answer.kind.as_deref(), Some("application/json"));
    assert_eq!(answer.body["name"], "home");
    let holds = answer.body["expires_in"].as_u64().unwrap();
    assert!((LIFE.as_secs() - 5..=LIFE.as_secs()).contains(&holds));
    let activations = deployment.activations().await;
    assert_eq!(activations.len(), 1, "{activations:?}");
    let activation = &activations[0];
    assert_eq!(activation.registration_limit(), Some(1));
    let expires = activation.expiration_date().unwrap();
    let due = asked + LIFE;
    assert!(*expires >= DateTime::from(due - Duration::from_secs(1)));
    assert!(*expires <= DateTime::from(due + Duration::from_secs(30)));
    let mut tags: Vec<_> = activation.tags().iter().collect();
    tags.sort_by_key(|tag| tag.key());
    let tags: Vec<_> = tags.iter().map(|tag| (tag.key(), tag.value())).collect();
    assert_eq!(
        tags,
        [
            ("zae-tunnel-deployment", &*deployment.id),
            ("zae-tunnel-owner", &format!("user:{ALICE}")),
            ("zae-tunnel-tunnel", "home"),
        ],
    );
}

#[tokio::test]
async fn the_code_holds_what_the_box_needs_and_nothing_of_the_owner() {
    let deployment = Deployment::new().await;

    let code = deployment.code(ALICE, "home").await;

    // Where the owner called.
    assert_eq!(code.broker, "https://broker.example");
    assert_eq!(code.region, "us-east-1");
    assert_eq!(code.name.as_str(), "home");
    let activations = deployment.activations().await;
    assert_eq!(activations[0].activation_id(), Some(&*code.activation_id));
    assert!(!code.activation_code.is_empty());
    assert!(!format!("{:?}", serde_json::to_value(&code)).contains(ALICE));
}

#[tokio::test]
async fn a_name_the_owner_already_uses_is_refused() {
    let deployment = Deployment::new().await;
    let first = deployment.code(ALICE, "home").await;

    // Before the code is used,
    let refused = deployment.ask(ALICE, "home").await;
    assert_eq!(refused.status, 409, "{refused:?}");
    assert_eq!(refused.body["error"], "name_taken");
    assert_eq!(
        refused.body["message"],
        "a registration code for your tunnel home still holds, for 10 more minutes",
    );
    assert_eq!(deployment.activations().await.len(), 1);

    // and from then on.
    deployment.register(&first, ALICE).await;
    for time in [0, 3600] {
        deployment.clock.advance(Duration::from_secs(time));
        let refused = deployment.ask(ALICE, "home").await;
        assert_eq!(refused.status, 409, "{refused:?}");
        assert_eq!(refused.body["error"], "name_taken");
        assert_eq!(
            refused.body["message"],
            "you already have a tunnel named home",
        );
    }
    deployment.code(ALICE, "desk").await;
}

#[tokio::test]
async fn two_owners_can_use_the_same_name() {
    let deployment = Deployment::new().await;

    let alices = deployment.code(ALICE, "home").await;
    let bobs = deployment.code(BOB, "home").await;

    assert_ne!(alices.tunnel, bobs.tunnel);
    assert_ne!(alices.activation_id, bobs.activation_id);
}

#[tokio::test]
async fn a_name_is_free_again_once_its_code_ran_out_unused() {
    let deployment = Deployment::new().await;
    let first = deployment.code(ALICE, "home").await;

    deployment.clock.advance(Duration::from_secs(540));
    assert_eq!(deployment.ask(ALICE, "home").await.status, 409);
    deployment.clock.advance(Duration::from_secs(60));
    let second = deployment.code(ALICE, "home").await;

    // Another registration, so another tunnel: a report of the first is not its own.
    assert_ne!(second.tunnel, first.tunnel);
    // And the first code is gone from the account.
    let activations = deployment.activations().await;
    let ids: Vec<_> = activations.iter().map(|a| a.activation_id()).collect();
    assert_eq!(ids, [Some(&*second.activation_id)]);
    // The second holds the name in its turn.
    assert_eq!(deployment.ask(ALICE, "home").await.status, 409);
}

#[tokio::test]
async fn what_aws_refuses_is_not_told_to_the_caller_and_holds_no_name() {
    let deployment = Deployment::new().await;
    let calls = ["PutItem", "CreateActivation", "UpdateItem"];
    for (count, call) in calls.into_iter().enumerate() {
        let name = call.to_lowercase();
        deployment.faults.set(call, Fault::Refused);
        let answer = deployment.ask(ALICE, &name).await;

        assert_eq!(answer.status, 503, "{call} {answer:?}");
        assert_eq!(answer.body["error"], "unavailable");
        let told = answer.body.to_string();
        for internal in SECRET.split(", ").chain([call, "Exception"]) {
            assert!(!told.contains(internal), "{call} {told}");
        }
        // An activation whose code was given to nobody is not left there either.
        assert_eq!(deployment.activations().await.len(), count, "{call}");

        deployment.faults.clear();
        deployment.code(ALICE, &name).await;
    }
}

/// Drops a call to the broker, as when its process ends, once a call of its own has
/// reached AWS.
#[tokio::test]
async fn a_broker_that_stops_midway_holds_the_name_no_longer_than_the_codes_life() {
    let deployment = Deployment::new().await;
    for call in ["PutItem", "CreateActivation", "UpdateItem"] {
        let name = call.to_lowercase();
        deployment.faults.set(call, Fault::NoAnswer);
        tokio::select! {
            answer = deployment.ask(ALICE, &name) => panic!("{call} {answer:?}"),
            () = deployment.faults.reached() => {}
        }

        deployment.faults.clear();
        assert_eq!(deployment.ask(ALICE, &name).await.status, 409, "{call}");
        deployment.clock.advance(LIFE);
        deployment.code(ALICE, &name).await;
    }
}

#[tokio::test]
async fn a_call_that_is_made_again_because_its_answer_was_lost_still_gets_the_code() {
    let deployment = Deployment::new().await;
    for call in ["PutItem", "CreateActivation", "UpdateItem"] {
        deployment.faults.set(call, Fault::LostOnce);
        deployment.code(ALICE, &call.to_lowercase()).await;
    }
    assert_eq!(deployment.list(ALICE).await.len(), 3);
}

#[tokio::test]
async fn a_name_whose_answers_are_all_lost_is_free_at_once() {
    let deployment = Deployment::new().await;
    for call in ["PutItem", "CreateActivation", "UpdateItem"] {
        let name = call.to_lowercase();
        deployment.faults.set(call, Fault::Lost);
        let answer = deployment.ask(ALICE, &name).await;
        assert_eq!(answer.status, 503, "{call} {answer:?}");

        deployment.faults.clear();
        deployment.code(ALICE, &name).await;
    }
}

#[tokio::test]
async fn the_time_a_code_holds_is_what_is_left_of_it_when_it_is_answered() {
    let deployment = Deployment::new().await;
    deployment.faults.set("CreateActivation", Fault::None);
    let (answer, ()) = tokio::join!(deployment.ask(ALICE, "home"), async {
        deployment.faults.reached().await;
        deployment.clock.advance(Duration::from_secs(60));
    });

    assert_eq!(answer.status, 201, "{answer:?}");
    let holds = answer.body["expires_in"].as_u64().unwrap();
    assert!((535..=540).contains(&holds), "{holds}");
}

#[tokio::test]
async fn of_two_that_ask_at_once_for_a_name_one_gets_the_code() {
    let deployment = Deployment::new().await;
    // The first time the name is new, and the second its code ran out.
    for _ in 0..2 {
        let answers = tokio::join!(
            deployment.ask(ALICE, "home"),
            deployment.ask(ALICE, "home"),
            deployment.ask(ALICE, "home"),
            deployment.ask(ALICE, "home"),
        );
        let mut statuses = [&answers.0, &answers.1, &answers.2, &answers.3].map(|a| a.status);
        statuses.sort();
        assert_eq!(statuses, [201, 409, 409, 409], "{answers:?}");
        assert_eq!(deployment.activations().await.len(), 1);
        deployment.clock.advance(LIFE);
    }
}

#[tokio::test]
async fn an_owner_is_listed_their_own_tunnels_and_nobody_elses() {
    let deployment = Deployment::new().await;
    let home = deployment.code(ALICE, "home").await;
    deployment.code(ALICE, "desk").await;
    deployment.code(BOB, "bobs").await;
    // Whose id begins as another's.
    deployment.code(&ALICE[..30], "other").await;
    deployment.register(&home, ALICE).await;

    let alices = deployment.list(ALICE).await;
    assert_eq!(alices.len(), 2, "{alices:?}");
    assert_eq!(alices[0]["name"], "desk");
    assert_eq!(alices[0]["mappings"], json!([]));
    let left = alices[0]["code_expires_in"].as_u64().unwrap();
    assert!((1..=LIFE.as_secs()).contains(&left), "{left}");
    assert_eq!(
        alices[1],
        json!({
            "name": "home",
            "mappings": [{"name": "web", "host": "127.0.0.1", "port": 8080}],
        }),
    );
    assert_eq!(deployment.list(BOB).await[0]["name"], "bobs");
    assert_eq!(deployment.list("nobody").await, [Value::Null; 0]);
}

#[tokio::test]
async fn a_tunnel_whose_code_ran_out_unused_is_not_listed() {
    let deployment = Deployment::new().await;
    let code = deployment.code(ALICE, "home").await;

    deployment.clock.advance(LIFE);
    assert_eq!(deployment.list(ALICE).await, [Value::Null; 0]);

    // The code was used in its last second, and the box's report comes after it.
    deployment.register(&code, ALICE).await;
    assert_eq!(deployment.list(ALICE).await[0]["name"], "home");
    assert_eq!(deployment.ask(ALICE, "home").await.status, 409);
}

/// DynamoDB returns at most 1 MB of items to one query.
#[tokio::test]
async fn every_tunnel_is_listed_when_they_do_not_fit_in_one_page() {
    let deployment = Deployment::new().await;
    let mappings = "a".repeat(300_000);
    for count in 0..8 {
        let code = deployment.code(ALICE, &format!("home-{count}")).await;
        deployment.register_as(&code, ALICE, &mappings).await;
    }
    let pages = deployment.query(ALICE).await;
    assert!(pages.last_evaluated_key.is_some(), "all fit in one page");

    let listed = deployment.list(ALICE).await;
    let names: Vec<_> = listed.iter().map(|tunnel| &tunnel["name"]).collect();
    assert_eq!(names.len(), 8, "{names:?}");
}

#[tokio::test]
async fn the_owner_is_who_api_gateway_verified_and_never_what_the_caller_sends() {
    let deployment = Deployment::new().await;
    let code = deployment.code(ALICE, "home").await;
    deployment.register(&code, ALICE).await;

    let sent = json!({"name": "bobs", "owner": ALICE, "sub": ALICE}).to_string();
    for method in ["GET", "POST"] {
        let mut event = event(BOB, method, "/tunnels", &sent);
        event["headers"]["x-owner"] = ALICE.into();
        event["headers"]["authorization"] = format!("Bearer {ALICE}").into();
        event["rawQueryString"] = format!("owner={ALICE}&sub={ALICE}").into();
        let answer = deployment.event(&event).await;
        assert!((200..300).contains(&answer.status), "{answer:?}");
        assert!(!answer.body.to_string().contains("home"), "{answer:?}");
    }
    let alices = deployment.list(ALICE).await;
    assert_eq!(alices.len(), 1, "{alices:?}");
}

#[tokio::test]
async fn a_call_with_no_persons_verified_token_is_not_served() {
    let deployment = Deployment::new().await;
    let claims = |claims: Value| json!({"jwt": {"claims": claims, "scopes": []}});
    for authorizer in [
        Value::Null,
        json!({}),
        claims(json!({})),
        claims(json!({"username": ALICE})),
        claims(json!({"sub": ""})),
        // An agent's, when its route comes to be.
        json!({"iam": {"userId": format!("AROAEXAMPLE:{ALICE}"), "accountId": "111122223333"}}),
        json!({"lambda": {"sub": ALICE}}),
    ] {
        for method in ["GET", "POST"] {
            let body = json!({"name": "home"}).to_string();
            let mut event = event(ALICE, method, "/tunnels", &body);
            event["requestContext"]["authorizer"] = authorizer.clone();
            let answer = deployment.event(&event).await;
            assert_eq!(answer.status, 401, "{authorizer} {answer:?}");
            assert_eq!(answer.body["error"], "sign_in_needed");
        }
    }
    assert_eq!(deployment.query(ALICE).await.count(), 0);
    assert_eq!(deployment.activations().await.len(), 0);
}

#[tokio::test]
async fn a_name_that_is_not_a_tunnels_is_refused() {
    let deployment = Deployment::new().await;
    for name in ["", "Home", "my desk", "a#b", "-a", &"a".repeat(64)] {
        let answer = deployment.ask(ALICE, name).await;
        assert_eq!(answer.status, 400, "{name:?} {answer:?}");
        assert_eq!(answer.body["error"], "invalid_name");
        let why = answer.body["message"].as_str().unwrap();
        assert!(why.contains("lower case letters"), "{why}");
    }
    for body in [
        "",
        "home",
        "{}",
        "[]",
        r#"{"name":1}"#,
        &json!({"name": "home", "more": "a".repeat(5000)}).to_string(),
    ] {
        let answer = deployment
            .event(&event(ALICE, "POST", "/tunnels", body))
            .await;
        assert_eq!(answer.status, 400, "{body:.20} {answer:?}");
        assert_eq!(answer.body["error"], "invalid_request");
    }
    assert_eq!(deployment.query(ALICE).await.count(), 0);
}
