//! The caps on an owner's sessions and on a deployment's: the handler, with its AWS
//! clients pointed at AWS's emulator.
#![cfg(target_os = "linux")]

mod emulator;
#[allow(dead_code)]
mod faults;
mod gateway;

use std::time::Duration;

use emulator::{Answer, Deployment, NOISE, jwk};
use faults::Fault;
use serde_json::{Value, json};

/// The life of a registration code here.
const LIFE: Duration = Duration::from_secs(600);

/// Two people, by their Cognito user ids.
const ALICE: &str = "11111111-2222-3333-4444-555555555555";
const BOB: &str = "66666666-7777-8888-9999-000000000000";

/// What a client sends to start a session to a tunnel's service `web`.
fn request(tunnel: &str) -> Value {
    json!({
        "tunnel": tunnel,
        "service": "web",
        "client_key": jwk("hSDwCYkwp1R0i33ctD73Wg2_Og0mOBr066SpjqqbTmo"),
        "protocols": [NOISE],
    })
}

async fn start(deployment: &Deployment, person: &str) -> Answer {
    let request = request("home");
    deployment.call(person, "POST", "/sessions", &request).await
}

/// A session of a person's, by what the broker calls it.
async fn started(deployment: &Deployment, person: &str) -> String {
    let answer = start(deployment, person).await;
    assert_eq!(answer.status, 201, "{answer:?}");
    answer.body["session"].as_str().unwrap().to_owned()
}

/// A deployment with a tunnel of Alice's and one of Bob's that can be started.
async fn online(deployment: Deployment) -> Deployment {
    let node = deployment.node().await;
    deployment.reported(ALICE, "home", &node).await;
    let node = deployment.node().await;
    deployment.reported(BOB, "home", &node).await;
    deployment
}

fn assert_capped(answer: &Answer) {
    assert_eq!(answer.status, 429, "{answer:?}");
    assert_eq!(answer.body["error"], "cap_reached", "{answer:?}");
}

#[tokio::test]
async fn the_eleventh_live_session_of_an_owner_is_refused() {
    let deployment = online(Deployment::new().await).await;
    for _ in 0..10 {
        started(&deployment, ALICE).await;
    }

    let answer = start(&deployment, ALICE).await;

    assert_capped(&answer);
    assert_eq!(
        answer.body["message"],
        "you can have 10 live sessions: end one, or ask again in 1 minute",
    );
    assert_eq!(answer.retry_after.as_deref(), Some("60"));
    assert_eq!(answer.body["retry_after"], 60);
    // It started none, and left nothing behind.
    assert_eq!(deployment.active_sessions().await.len(), 10);
    assert_eq!(deployment.session_records(ALICE).await.len(), 10);
    // Another's are their own.
    started(&deployment, BOB).await;
}

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

async fn terminate(deployment: &Deployment, person: &str, session: &str) {
    let request = json!({"session": session});
    let answer = deployment
        .call(person, "POST", "/terminate", &request)
        .await;
    assert_eq!(answer.status, 200, "{answer:?}");
}

#[tokio::test]
async fn an_owners_start_past_the_daily_cap_is_refused_until_a_day_after_the_first() {
    let mut deployment = online(Deployment::new().await).await;
    deployment.limit_sessions(10, 3, 1000);
    for wait in [0, 3600, 3600] {
        deployment.clock.advance(Duration::from_secs(wait));
        // None stays live, so that only the starts count.
        let session = started(&deployment, ALICE).await;
        terminate(&deployment, ALICE, &session).await;
    }

    let answer = start(&deployment, ALICE).await;

    assert_capped(&answer);
    // Until the first counts no more.
    let wait = DAY.as_secs() - 2 * 3600;
    let told: u64 = answer.retry_after.as_deref().unwrap().parse().unwrap();
    assert!((wait - 10..=wait).contains(&told), "{told}");
    assert_eq!(answer.body["retry_after"], told);
    assert_eq!(
        answer.body["message"],
        "you can start 3 sessions a day: ask again in 22 hours",
    );
    assert_eq!(deployment.active_sessions().await.len(), 0);
    assert_eq!(deployment.session_records(ALICE).await.len(), 0);
    started(&deployment, BOB).await;

    deployment.clock.advance(Duration::from_secs(told - 10));
    assert_capped(&start(&deployment, ALICE).await);
    deployment.clock.advance(Duration::from_secs(10));
    started(&deployment, ALICE).await;
    assert_capped(&start(&deployment, ALICE).await);
}

#[tokio::test]
async fn a_start_past_the_deployments_daily_cap_is_refused_and_counts_for_nobody() {
    let mut deployment = online(Deployment::new().await).await;
    deployment.limit_sessions(2, 3, 2);
    started(&deployment, ALICE).await;
    deployment.clock.advance(Duration::from_secs(3600));
    started(&deployment, BOB).await;

    let answer = start(&deployment, ALICE).await;

    assert_capped(&answer);
    assert_eq!(
        answer.body["message"],
        "this deployment starts 2 sessions a day, of all its owners: ask again in 23 hours",
    );
    let wait = DAY.as_secs() - 3600;
    let told: u64 = answer.retry_after.as_deref().unwrap().parse().unwrap();
    assert!((wait - 10..=wait).contains(&told), "{told}");
    assert_eq!(deployment.active_sessions().await.len(), 2);
    assert_eq!(deployment.session_records(ALICE).await.len(), 1);
    assert_capped(&start(&deployment, BOB).await);
    // What was refused took none of her own places, and none of her starts.
    deployment.limit_sessions(2, 3, 1000);
    started(&deployment, ALICE).await;
    let answer = start(&deployment, ALICE).await;
    assert_capped(&answer);
    let message = answer.body["message"].as_str().unwrap();
    assert!(
        message.starts_with("you can have 2 live sessions"),
        "{message}"
    );
}

/// Ends a session with the account's own credentials, as its agent ends one whose client it
/// has not heard for its `away`: the broker is not told.
async fn end_outside(deployment: &Deployment, person: &str, session: &str) {
    let records = deployment.session_records(person).await;
    let record = records.iter().find(|record| record.id.as_str() == session);
    let aws_id = record.unwrap().aws_id().unwrap();
    let ended = deployment.ssm.terminate_session().session_id(aws_id);
    ended.send().await.unwrap();
}

async fn further(deployment: &Deployment, person: &str, session: &str) -> Answer {
    let request = json!({"session": session, "service": "web"});
    deployment.call(person, "POST", "/grants", &request).await
}

#[tokio::test]
async fn a_session_that_ended_unannounced_frees_its_place_and_gets_no_further_grant() {
    let mut deployment = online(Deployment::new().await).await;
    deployment.limit_sessions(2, 200, 1000);
    let ended = started(&deployment, ALICE).await;
    let other = started(&deployment, ALICE).await;
    end_outside(&deployment, ALICE, &ended).await;

    let answer = start(&deployment, ALICE).await;

    assert_eq!(answer.status, 201, "{answer:?}");
    let records = deployment.session_records(ALICE).await;
    let mut ids: Vec<_> = records.iter().map(|record| record.id.to_string()).collect();
    ids.sort();
    let mut expected = vec![
        other.clone(),
        answer.body["session"].as_str().unwrap().into(),
    ];
    expected.sort();
    assert_eq!(ids, expected);
    assert_capped(&start(&deployment, ALICE).await);
    // As for a session that is not hers.
    let bobs = started(&deployment, BOB).await;
    let refused = further(&deployment, ALICE, &ended).await;
    assert_eq!(refused.status, 404, "{refused:?}");
    assert_eq!(refused.body["error"], "no_such_session");
    assert_eq!(refused, further(&deployment, ALICE, &bobs).await);
    assert_eq!(further(&deployment, ALICE, &other).await.status, 201);
}

#[tokio::test]
async fn a_place_that_no_client_was_given_is_free_a_minute_after_its_start() {
    let mut deployment = online(Deployment::new().await).await;
    deployment.limit_sessions(1, 200, 1000);
    // AWS's answer is lost, so nobody knows whether it started one.
    deployment.faults.set("StartSession", Fault::LostOnce);
    assert_eq!(start(&deployment, ALICE).await.status, 503);
    assert_capped(&start(&deployment, ALICE).await);
    deployment.clock.advance(Duration::from_secs(60));
    let session = started(&deployment, ALICE).await;

    // The place stays when it cannot be removed, and its record goes.
    deployment.faults.set("UpdateItem DELETE", Fault::Refused);
    let request = json!({"session": session});
    let ended = deployment.call(ALICE, "POST", "/terminate", &request).await;
    assert_eq!(ended.status, 200, "{ended:?}");
    deployment.faults.clear();
    assert_capped(&start(&deployment, ALICE).await);
    deployment.clock.advance(Duration::from_secs(60));
    started(&deployment, ALICE).await;
}

#[tokio::test]
async fn a_resume_and_a_further_grant_count_as_no_start() {
    let mut deployment = online(Deployment::new().await).await;
    deployment.limit_sessions(1, 2, 2);
    let session = started(&deployment, ALICE).await;

    for _ in 0..3 {
        let request = json!({"session": session});
        let resumed = deployment.call(ALICE, "POST", "/resume", &request).await;
        assert_eq!(resumed.status, 200, "{resumed:?}");
        assert_eq!(further(&deployment, ALICE, &session).await.status, 201);
    }

    assert_eq!(deployment.active_sessions().await.len(), 1);
    terminate(&deployment, ALICE, &session).await;
    let session = started(&deployment, ALICE).await;
    terminate(&deployment, ALICE, &session).await;
    let answer = start(&deployment, ALICE).await;
    assert_capped(&answer);
    let message = answer.body["message"].as_str().unwrap();
    assert!(
        message.starts_with("you can start 2 sessions a day"),
        "{message}"
    );
}

/// The session of the one of two answers that started one, while the other is refused.
fn one_of(one: Answer, two: Answer) -> String {
    let (won, lost) = if one.status == 201 {
        (one, two)
    } else {
        (two, one)
    };
    assert_eq!(won.status, 201, "{won:?}");
    assert_capped(&lost);
    won.body["session"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn two_starts_at_the_same_moment_do_not_both_take_the_last_place() {
    let mut deployment = online(Deployment::new().await).await;
    // Her last live place.
    deployment.limit_sessions(1, 200, 1000);
    for _ in 0..3 {
        let (one, two) = tokio::join!(start(&deployment, ALICE), start(&deployment, ALICE));
        let session = one_of(one, two);
        terminate(&deployment, ALICE, &session).await;
    }
    // The deployment's last start today, after those three.
    deployment.limit_sessions(10, 200, 4);
    let (one, two) = tokio::join!(start(&deployment, ALICE), start(&deployment, BOB));
    one_of(one, two);
    assert_eq!(deployment.active_sessions().await.len(), 1);
}

#[tokio::test]
async fn a_start_under_way_holds_its_place() {
    let mut deployment = online(Deployment::new().await).await;
    deployment.limit_sessions(1, 200, 1000);
    deployment.faults.set("StartSession", Fault::HeldOnce);
    let first = start(&deployment, ALICE);
    let second = async {
        deployment.faults.reached().await;
        let answer = start(&deployment, ALICE).await;
        deployment.faults.release();
        answer
    };

    let (first, second) = tokio::join!(first, second);

    assert_eq!(first.status, 201, "{first:?}");
    assert_capped(&second);
}

/// AWS's emulator never throttles a start, so the fault stands between the handler and its
/// Systems Manager client.
#[tokio::test]
async fn a_start_that_aws_throttles_is_tried_again_briefly_and_then_is_busy() {
    let mut deployment = online(Deployment::new().await).await;
    deployment.limit_sessions(1, 1, 1);
    deployment.faults.set("StartSession", Fault::ThrottledOnce);
    let session = started(&deployment, ALICE).await;
    terminate(&deployment, ALICE, &session).await;
    deployment.limit_sessions(1, 2, 2);
    deployment.faults.set("StartSession", Fault::Throttled);
    let asked = std::time::Instant::now();

    let answer = start(&deployment, ALICE).await;

    assert!(
        asked.elapsed() < Duration::from_secs(3),
        "{:?}",
        asked.elapsed()
    );
    assert_eq!(answer.status, 503, "{answer:?}");
    assert_eq!(answer.body["error"], "busy");
    assert_eq!(
        answer.body["message"],
        "AWS starts no more sessions in this account for now: try again in a few seconds",
    );
    assert!(
        !answer.body.to_string().contains("Rate exceeded"),
        "{answer:?}"
    );
    assert_eq!(deployment.active_sessions().await.len(), 0);
    assert_eq!(deployment.session_records(ALICE).await, []);
    // It took no place, and counts as no start.
    deployment.faults.clear();
    started(&deployment, ALICE).await;
}
