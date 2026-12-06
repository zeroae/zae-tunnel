//! Removing a tunnel, by its owner or by its device: the handler, with its AWS clients
//! pointed at AWS's emulator. The emulator lets nothing register with an activation, so
//! the managed nodes that are deregistered are a stand-in's.
#![cfg(target_os = "linux")]

mod emulator;
#[allow(dead_code)]
mod faults;
mod gateway;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aws_sdk_dynamodb::types::AttributeValue;
use emulator::{Answer, Deployment, NOISE, TUNNEL_X, jwk};
use faults::{Fault, SECRET};
use gateway::{event, node_identity};
use serde_json::{Value, json};

/// The life of a registration code here.
const LIFE: Duration = Duration::from_secs(600);

/// Two people, by their Cognito user ids.
const ALICE: &str = "11111111-2222-3333-4444-555555555555";
const BOB: &str = "66666666-7777-8888-9999-000000000000";

/// Where a client's public key is.
const CLIENT_X: &str = "hSDwCYkwp1R0i33ctD73Wg2_Og0mOBr066SpjqqbTmo";

async fn start(deployment: &Deployment, person: &str, tunnel: &str) -> Answer {
    let request = json!({
        "tunnel": tunnel,
        "service": "web",
        "client_key": jwk(CLIENT_X),
        "protocols": [NOISE],
    });
    deployment.call(person, "POST", "/sessions", &request).await
}

/// A session to a tunnel of a person's, by what the broker calls it.
async fn started(deployment: &Deployment, person: &str, tunnel: &str) -> String {
    let answer = start(deployment, person, tunnel).await;
    assert_eq!(answer.status, 201, "{answer:?}");
    answer.body["session"].as_str().unwrap().to_owned()
}

/// A tunnel of a person's whose agent has reported, at a managed node of its own.
async fn online(deployment: &Deployment, person: &str, tunnel: &str) -> String {
    let node = deployment.node().await;
    deployment.faults.list_node(&node, None);
    deployment.reported(person, tunnel, &node).await;
    node
}

async fn remove(deployment: &Deployment, person: &str, tunnel: &str) -> Answer {
    let request = json!({"tunnel": tunnel});
    deployment.call(person, "POST", "/remove", &request).await
}

/// The names of a person's tunnels, as they are listed.
async fn names(deployment: &Deployment, person: &str) -> Vec<Value> {
    let listed = deployment.list(person).await;
    listed
        .into_iter()
        .map(|tunnel| tunnel["name"].clone())
        .collect()
}

#[tokio::test]
async fn an_owner_removes_a_tunnel_and_its_live_sessions_end_with_its_node() {
    let deployment = Deployment::new().await;
    let node = online(&deployment, ALICE, "home").await;
    let other = online(&deployment, ALICE, "desk").await;
    started(&deployment, ALICE, "home").await;
    started(&deployment, ALICE, "home").await;
    let kept = started(&deployment, ALICE, "desk").await;

    let answer = remove(&deployment, ALICE, "home").await;

    assert_eq!(answer.status, 200, "{answer:?}");
    assert_eq!(answer.body, json!({"tunnel": "home"}));
    let active = deployment.active_sessions().await;
    let targets: Vec<_> = active.iter().map(|session| session.target()).collect();
    assert_eq!(targets, [Some(&*other)]);
    let records = deployment.session_records(ALICE).await;
    let records: Vec<_> = records.iter().map(|record| record.id.as_str()).collect();
    assert_eq!(records, [kept]);
    assert_eq!(names(&deployment, ALICE).await, ["desk"]);
    assert_eq!(deployment.faults.deregistered(), [node]);
}

async fn call(deployment: &Deployment, path: &str, session: &str) -> Answer {
    let request = json!({"session": session, "service": "web"});
    deployment.call(ALICE, "POST", path, &request).await
}

/// What a client of Alice's is answered for a tunnel and a session of it.
async fn refused(deployment: &Deployment, session: &str) -> Vec<(u16, Value)> {
    let check = json!({"tunnel": "home", "service": "web"});
    let answers = [
        start(deployment, ALICE, "home").await,
        deployment.call(ALICE, "POST", "/check", &check).await,
        call(deployment, "/grants", session).await,
        call(deployment, "/resume", session).await,
    ];
    let answers = answers.into_iter();
    answers
        .map(|answer| (answer.status, answer.body["error"].clone()))
        .collect()
}

#[tokio::test]
async fn nothing_is_started_granted_or_resumed_for_a_removed_tunnel_and_its_name_is_free() {
    let deployment = Deployment::new().await;
    online(&deployment, ALICE, "home").await;
    let session = started(&deployment, ALICE, "home").await;

    let answer = remove(&deployment, ALICE, "home").await;
    assert_eq!(answer.status, 200, "{answer:?}");

    assert_eq!(
        refused(&deployment, &session).await,
        [
            (404, json!("no_such_service")),
            (404, json!("no_such_service")),
            (404, json!("no_such_session")),
            (404, json!("no_such_session")),
        ],
    );
    assert!(deployment.active_sessions().await.is_empty());
    let again = remove(&deployment, ALICE, "home").await;
    assert_eq!(again.status, 404, "{again:?}");
    assert_eq!(again.body["error"], "no_such_tunnel");
    let code = deployment.ask(ALICE, "home").await;
    assert_eq!(code.status, 201, "{code:?}");
}

#[tokio::test]
async fn only_its_owner_removes_a_tunnel_and_whatever_else_is_one_answer() {
    let deployment = Deployment::new().await;
    online(&deployment, ALICE, "home").await;
    started(&deployment, ALICE, "home").await;
    let bobs = online(&deployment, BOB, "desk").await;
    // A code that ran out unused leaves the name free, and so no tunnel.
    let mut short = Deployment::new().await;
    short.codes_hold(Duration::from_secs(1));

    let mut answers = Vec::new();
    for (person, tunnel) in [(BOB, "home"), (ALICE, "desk"), (ALICE, "none")] {
        answers.push(remove(&deployment, person, tunnel).await);
    }
    // Whatever a caller says of who they are.
    let body = json!({"tunnel": "home", "owner": ALICE}).to_string();
    let mut event = event(BOB, "POST", "/remove", &body);
    event["headers"]["x-owner"] = ALICE.into();
    event["rawQueryString"] = format!("owner={ALICE}&sub={ALICE}").into();
    answers.push(deployment.event(&event).await);
    short.code(ALICE, "gone").await;
    tokio::time::sleep(Duration::from_millis(1100)).await;
    answers.push(remove(&short, ALICE, "gone").await);

    for answer in &answers {
        assert_eq!(answer.status, 404, "{answer:?}");
        assert_eq!(answer.body["error"], "no_such_tunnel");
    }
    assert_eq!(deployment.active_sessions().await.len(), 1);
    assert_eq!(names(&deployment, ALICE).await, ["home"]);
    assert_eq!(names(&deployment, BOB).await, ["desk"]);
    assert_eq!(deployment.faults.deregistered(), Vec::<String>::new());
    // Bob's is his to remove.
    let answer = remove(&deployment, BOB, "desk").await;
    assert_eq!(answer.status, 200, "{answer:?}");
    assert_eq!(deployment.faults.deregistered(), [bobs]);
    assert_eq!(names(&deployment, ALICE).await, ["home"]);
}

/// A report of the agent of Alice's tunnel, as its node signs it.
async fn report(deployment: &Deployment, node: &str) -> Answer {
    let tunnel = deployment.tunnel_record(ALICE, "home").await.id;
    let sent = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let report = json!({
        "tunnel": tunnel,
        "public_key": jwk(TUNNEL_X),
        "protocols": [NOISE],
        "services": [{"name": "web", "host": "127.0.0.1", "port": 8080}],
        "sent": sent.as_millis() as u64,
    });
    deployment.report(node, &report).await
}

#[tokio::test]
async fn a_removal_that_fails_midway_lets_nothing_go_on_and_is_done_when_asked_again() {
    for call in [
        "TerminateSession",
        "DeregisterManagedInstance",
        "DeleteItem",
    ] {
        let deployment = Deployment::new().await;
        let node = online(&deployment, ALICE, "home").await;
        let session = started(&deployment, ALICE, "home").await;
        deployment.faults.set(call, Fault::Denied);

        let answer = remove(&deployment, ALICE, "home").await;

        assert_eq!(answer.status, 503, "{call} {answer:?}");
        assert_eq!(answer.body["error"], "unavailable");
        for internal in SECRET.split(", ").chain([call, "Exception"]) {
            assert!(!answer.body.to_string().contains(internal), "{answer:?}");
        }
        // While AWS fails, and after.
        for fails in [true, false] {
            let [start, check, grant, resume] = &refused(&deployment, &session).await[..] else {
                panic!("not four answers");
            };
            assert_eq!(start, &(404, json!("no_such_service")), "{call} {fails}");
            assert_eq!(check, &(404, json!("no_such_service")), "{call} {fails}");
            let gone = [json!("no_such_service"), json!("no_such_session")];
            assert!(
                grant.0 == 404 && gone.contains(&grant.1),
                "{call} {grant:?}"
            );
            assert_eq!(resume, &(404, json!("no_such_session")), "{call} {fails}");
            deployment.faults.clear();
        }
        assert_eq!(names(&deployment, ALICE).await, Vec::<Value>::new());

        let answer = remove(&deployment, ALICE, "home").await;

        assert_eq!(answer.status, 200, "{call} {answer:?}");
        assert!(deployment.active_sessions().await.is_empty(), "{call}");
        assert_eq!(deployment.faults.deregistered(), [&*node], "{call}");
        let code = deployment.ask(ALICE, "home").await;
        assert_eq!(code.status, 201, "{call} {code:?}");
    }
}

#[tokio::test]
async fn the_device_of_a_tunnel_that_is_being_removed_or_is_gone_reports_nothing() {
    let deployment = Deployment::new().await;
    // A device that registered, which the emulator has none of.
    let node = "mi-0123456789abcdef0";
    deployment.faults.list_node(node, None);
    deployment.reported(ALICE, "home", node).await;
    assert_eq!(report(&deployment, node).await.status, 200);
    deployment
        .faults
        .set("DeregisterManagedInstance", Fault::Denied);
    assert_eq!(remove(&deployment, ALICE, "home").await.status, 503);

    let being_removed = report(&deployment, node).await;
    deployment.faults.clear();
    let tunnel = deployment.tunnel_record(ALICE, "home").await.id;
    assert_eq!(remove(&deployment, ALICE, "home").await.status, 200);
    let report = json!({
        "tunnel": tunnel,
        "public_key": jwk(TUNNEL_X),
        "protocols": [NOISE],
        "services": [],
        "sent": SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64,
    });
    let gone = deployment.report(node, &report).await;

    for answer in [being_removed, gone] {
        assert_eq!(answer.status, 403, "{answer:?}");
        assert_eq!(answer.body["error"], "not_your_tunnel");
    }
    assert_eq!(names(&deployment, ALICE).await, Vec::<Value>::new());
}

#[tokio::test]
async fn a_session_that_starts_while_its_tunnel_is_removed_ends_and_is_given_to_nobody() {
    let deployment = Deployment::new().await;
    online(&deployment, ALICE, "home").await;
    // AWS has started the session, and the broker has not recorded it yet.
    deployment.faults.set("UpdateItem SET", Fault::HeldOnce);
    let removed = async {
        deployment.faults.reached().await;
        let answer = remove(&deployment, ALICE, "home").await;
        deployment.faults.release();
        answer
    };

    let (started, removed) = tokio::join!(start(&deployment, ALICE, "home"), removed);

    assert_eq!(removed.status, 200, "{removed:?}");
    assert_eq!(started.status, 404, "{started:?}");
    assert_eq!(started.body["error"], "no_such_service");
    assert!(deployment.active_sessions().await.is_empty());
    assert!(deployment.session_records(ALICE).await.is_empty());
}

/// What a device asks the broker with to remove its tunnel, as a node signs it.
async fn deregister(deployment: &Deployment, node: &str, tunnel: &str) -> Answer {
    let request = json!({"tunnel": tunnel});
    let user_arn = format!("{}{node}", node_identity(&deployment.node_role));
    deployment.signed(&user_arn, "/deregister", &request).await
}

#[tokio::test]
async fn a_device_removes_its_own_tunnel_and_no_other() {
    let deployment = Deployment::new().await;
    let instance = deployment.node().await;
    let code = deployment.reported(ALICE, "home", &instance).await;
    started(&deployment, ALICE, "home").await;
    online(&deployment, ALICE, "desk").await;
    let desk = deployment.tunnel_record(ALICE, "desk").await.id.to_string();
    // The device that registered it, which the emulator has none of.
    let node = "mi-0123456789abcdef0";
    deployment.faults.list_node(node, None);
    deployment
        .change(&code, ALICE, "kept", AttributeValue::S(node.into()))
        .await;
    let tunnel = code.tunnel.to_string();

    let mut refused = Vec::new();
    for (node, tunnel) in [
        ("mi-0fedcba9876543210", &*tunnel),
        (node, &*desk),
        (node, "5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11"),
    ] {
        refused.push(deregister(&deployment, node, tunnel).await);
    }
    for answer in &refused {
        assert_eq!(answer.status, 403, "{answer:?}");
        assert_eq!(answer.body["error"], "not_your_tunnel");
    }
    let request = json!({"tunnel": tunnel});
    let person = deployment
        .call(ALICE, "POST", "/deregister", &request)
        .await;
    assert_eq!(person.status, 403, "{person:?}");
    assert_eq!(person.body["error"], "not_a_node");
    assert_eq!(deployment.active_sessions().await.len(), 1);

    let answer = deregister(&deployment, node, &tunnel).await;

    assert_eq!(answer.status, 200, "{answer:?}");
    assert_eq!(answer.body, json!({"tunnel": tunnel}));
    assert!(deployment.active_sessions().await.is_empty());
    assert_eq!(names(&deployment, ALICE).await, ["desk"]);
    assert_eq!(deployment.faults.deregistered(), [node]);
    // A device that asks again is told that it is done.
    let again = deregister(&deployment, node, &tunnel).await;
    assert_eq!(again.status, 403, "{again:?}");
    assert_eq!(again.body["error"], "not_your_tunnel");
}

#[tokio::test]
async fn a_tunnel_whose_code_no_device_has_used_is_removed_with_its_code() {
    let deployment = Deployment::new().await;
    let code = deployment.code(ALICE, "home").await;

    let answer = remove(&deployment, ALICE, "home").await;

    assert_eq!(answer.status, 200, "{answer:?}");
    let activations = deployment.activations().await;
    let ids: Vec<_> = activations.iter().map(|it| it.activation_id()).collect();
    assert!(!ids.contains(&Some(&*code.activation_id)), "{ids:?}");
    assert_eq!(names(&deployment, ALICE).await, Vec::<Value>::new());
    assert_eq!(deployment.ask(ALICE, "home").await.status, 201);
}

#[tokio::test]
async fn a_tunnel_whose_device_registered_and_never_reported_is_removed_with_its_node() {
    let deployment = Deployment::new().await;
    let code = deployment.code(ALICE, "home").await;
    // The device ran the registration, and its agent has not reported. The emulator lets
    // nothing register, so the node is the stand-in's.
    let node = "mi-0123456789abcdef0";
    deployment.faults.list_node(node, Some(&code.activation_id));
    // Another's, which the removal leaves alone.
    let other = deployment.code(ALICE, "desk").await;
    deployment
        .faults
        .list_node("mi-0fedcba9876543210", Some(&other.activation_id));

    let answer = remove(&deployment, ALICE, "home").await;

    assert_eq!(answer.status, 200, "{answer:?}");
    assert_eq!(deployment.faults.deregistered(), [node]);
    let activations = deployment.activations().await;
    let ids: Vec<_> = activations.iter().map(|it| it.activation_id()).collect();
    assert!(!ids.contains(&Some(&*code.activation_id)), "{ids:?}");
    assert_eq!(names(&deployment, ALICE).await, ["desk"]);
    assert_eq!(deployment.ask(ALICE, "home").await.status, 201);
}

#[tokio::test]
async fn the_removal_of_a_tunnel_whose_device_never_reported_that_fails_midway_is_done_when_asked_again()
 {
    for call in [
        "DescribeInstanceInformation",
        "DeregisterManagedInstance",
        "DeleteActivation",
    ] {
        let deployment = Deployment::new().await;
        let code = deployment.code(ALICE, "home").await;
        let node = "mi-0123456789abcdef0";
        deployment.faults.list_node(node, Some(&code.activation_id));
        deployment.faults.set(call, Fault::Denied);

        let answer = remove(&deployment, ALICE, "home").await;

        assert_eq!(answer.status, 503, "{call} {answer:?}");
        assert_eq!(answer.body["error"], "unavailable", "{call}");
        deployment.faults.clear();
        assert_eq!(
            names(&deployment, ALICE).await,
            Vec::<Value>::new(),
            "{call}"
        );

        let answer = remove(&deployment, ALICE, "home").await;

        assert_eq!(answer.status, 200, "{call} {answer:?}");
        assert_eq!(deployment.faults.deregistered(), [node], "{call}");
        let activations = deployment.activations().await;
        let ids: Vec<_> = activations.iter().map(|it| it.activation_id()).collect();
        assert!(!ids.contains(&Some(&*code.activation_id)), "{call} {ids:?}");
        assert_eq!(deployment.ask(ALICE, "home").await.status, 201, "{call}");
    }
}
