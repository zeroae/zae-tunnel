//! What a tunnel's agent reports: the handler, with its AWS clients pointed at AWS's
//! emulator. The emulator has no managed node that registered with an activation, so the
//! listing of those, which is AWS's word on who registered with what, is a stand-in's.
#![cfg(target_os = "linux")]

mod emulator;
#[allow(dead_code)]
mod faults;
mod gateway;

use std::time::Duration;

use emulator::{Answer, Deployment, NOISE, TUNNEL_X, jwk};
use faults::{Fault, SECRET};
use gateway::{event, node_identity};
use serde_json::{Value, json};
use tokio::time::timeout;
use zae_tunnel_types::RegistrationCode;

/// The life of a registration code here.
const LIFE: Duration = Duration::from_secs(600);

/// Two people, by their Cognito user ids.
const ALICE: &str = "11111111-2222-3333-4444-555555555555";

const BOB: &str = "66666666-7777-8888-9999-000000000000";

/// Two boxes, by the ids AWS gave their nodes.
const NODE: &str = "mi-0123456789abcdef0";
const OTHER_NODE: &str = "mi-0fedcba9876543210";

/// Where another public key is.
const OTHER_X: &str = "hSDwCYkwp1R0i33ctD73Wg2_Og0mOBr066SpjqqbTmo";

/// What the agent of a tunnel reports.
fn report(code: &RegistrationCode) -> Value {
    json!({
        "tunnel": code.tunnel,
        "public_key": jwk(TUNNEL_X),
        "protocols": [NOISE],
    })
}

/// A tunnel whose code a box has used, so that AWS lists its node.
async fn used(deployment: &Deployment, person: &str, name: &str, node: &str) -> RegistrationCode {
    let code = deployment.code(person, name).await;
    deployment.faults.list_node(node, Some(&code.activation_id));
    code
}

#[tokio::test]
async fn a_report_of_the_tunnels_node_registers_the_tunnel_with_its_key_and_protocols() {
    let deployment = Deployment::new().await;
    let code = used(&deployment, ALICE, "home", NODE).await;
    let waiting = deployment.list(ALICE).await;
    assert!(waiting[0]["code_expires_in"].is_u64(), "{waiting:?}");

    let answer = deployment.report(NODE, &report(&code)).await;

    assert_eq!(answer.status, 200, "{answer:?}");
    assert_eq!(answer.body, json!({"lowest_agent_version": "0.1.0"}));
    // Nothing is left to wait for, however late it is.
    deployment.clock.advance(LIFE * 1000);
    assert_eq!(
        deployment.list(ALICE).await,
        [json!({"name": "home", "mappings": []})]
    );
    let record = deployment.tunnel_record(ALICE, "home").await;
    assert_eq!(record.id, code.tunnel);
    assert_eq!(record.node_id(), Some(NODE));
    assert_eq!(
        serde_json::to_value(record.public_key).unwrap(),
        jwk(TUNNEL_X)
    );
    assert_eq!(
        serde_json::to_value(record.protocols).unwrap(),
        json!([NOISE])
    );
}

fn assert_refused(answer: &Answer, status: u16, error: &str, what: &str) {
    assert_eq!(answer.status, status, "{what}: {answer:?}");
    assert_eq!(answer.body["error"], error, "{what}");
}

/// A tunnel that nobody has reported.
async fn assert_waits(deployment: &Deployment, person: &str, name: &str, what: &str) {
    let record = deployment.tunnel_record(person, name).await;
    assert_eq!(record.node_id(), None, "{what}");
    assert_eq!(record.public_key, None, "{what}");
}

#[tokio::test]
async fn a_report_of_anybody_but_a_node_of_the_deployment_is_refused() {
    let deployment = Deployment::new().await;
    let code = used(&deployment, ALICE, "home", NODE).await;
    let report = report(&code);
    let ours = node_identity(&deployment.node_role);
    let sts = "arn:aws:sts::111122223333:assumed-role";
    for user_arn in [
        // A developer, who may sign any call of the account's.
        format!("{sts}/AWSReservedSSO_AdministratorAccess_0123456789abcdef/dev@example.com"),
        format!("{sts}/AWSReservedSSO_AdministratorAccess_0123456789abcdef/{NODE}"),
        "arn:aws:iam::111122223333:user/dev".into(),
        // Other roles, accounts and partitions, with names like ours.
        format!("{sts}/{}-2/{NODE}", deployment.node_role),
        format!("{sts}/a{}/{NODE}", deployment.node_role),
        ours.replace("111122223333", "444455556666") + NODE,
        ours.replace("arn:aws:", "arn:aws-cn:") + NODE,
        // Our role, and no node.
        ours.clone(),
        format!("{ours}dev@example.com"),
        format!("{ours}i-0123456789abcdef0"),
        format!("{ours}{NODE}/more"),
        format!("{ours}{NODE} "),
        format!("{ours}mi-"),
        format!("{ours}mi-0123456789ABCDEF0"),
        String::new(),
    ] {
        let answer = deployment.signed(&user_arn, "/report", &report).await;

        assert_refused(&answer, 403, "not_a_node", &user_arn);
        assert_waits(&deployment, ALICE, "home", &user_arn).await;
    }
    // The tunnel's own owner, whose token API Gateway verified.
    let answer = deployment.call(ALICE, "POST", "/report", &report).await;
    assert_refused(&answer, 403, "not_a_node", "a person");
    // A call that API Gateway let through as nobody's.
    let mut nobodys = event("nobody", "POST", "/report", &report.to_string());
    let context = nobodys["requestContext"].as_object_mut().unwrap();
    context.remove("authorizer");
    let answer = deployment.event(&nobodys).await;
    assert_refused(&answer, 403, "not_a_node", "nobody");
    assert_waits(&deployment, ALICE, "home", "nobody").await;
}

#[tokio::test]
async fn a_node_is_no_person() {
    let deployment = Deployment::new().await;
    used(&deployment, ALICE, "home", NODE).await;
    let user_arn = format!("{}{NODE}", node_identity(&deployment.node_role));

    for path in ["/tunnels", "/check", "/sessions"] {
        let answer = deployment.signed(&user_arn, path, &json!({})).await;

        assert_refused(&answer, 401, "sign_in_needed", path);
    }
}

#[tokio::test]
async fn a_report_is_taken_only_for_the_tunnel_whose_node_signed_it() {
    let deployment = Deployment::new().await;
    let home = used(&deployment, ALICE, "home", NODE).await;
    let desk = used(&deployment, ALICE, "desk", OTHER_NODE).await;
    let office = deployment.code(BOB, "office").await;
    let nodeless = "mi-00000000000000000";
    deployment.faults.list_node(nodeless, None);

    // Before any has reported: another tunnel of the owner's, another owner's, and a
    // node that no activation is known of.
    for (node, code, person, name) in [
        (OTHER_NODE, &home, ALICE, "home"),
        (NODE, &desk, ALICE, "desk"),
        (NODE, &office, BOB, "office"),
        (nodeless, &home, ALICE, "home"),
    ] {
        let answer = deployment.report(node, &report(code)).await;

        assert_refused(&answer, 403, "not_your_tunnel", name);
        assert_waits(&deployment, person, name, name).await;
    }
    // A tunnel that is not there, and what is no tunnel's id.
    for id in [
        "5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11",
        "",
        &"a".repeat(3000),
    ] {
        let mut other = report(&home);
        other["tunnel"] = json!(id);
        let answer = deployment.report(NODE, &other).await;
        assert_refused(&answer, 403, "not_your_tunnel", id);
    }

    // And after.
    let answer = deployment.report(NODE, &report(&home)).await;
    assert_eq!(answer.status, 200, "{answer:?}");
    let mut stolen = report(&home);
    stolen["public_key"] = jwk(OTHER_X);
    // Not even by one that AWS says used the same code.
    deployment
        .faults
        .list_node(nodeless, Some(&home.activation_id));
    for node in [OTHER_NODE, nodeless] {
        let answer = deployment.report(node, &stolen).await;
        assert_refused(&answer, 403, "not_your_tunnel", node);
    }
    let record = deployment.tunnel_record(ALICE, "home").await;
    assert_eq!(record.node_id(), Some(NODE));
    assert_eq!(
        serde_json::to_value(record.public_key).unwrap(),
        jwk(TUNNEL_X)
    );
}

#[tokio::test]
async fn the_id_of_a_session_is_no_tunnels() {
    let deployment = Deployment::new().await;
    let code = used(&deployment, ALICE, "home", NODE).await;
    let online = deployment.node().await;
    deployment.reported(ALICE, "desk", &online).await;
    let request = json!({
        "tunnel": "desk",
        "mapping": "web",
        "client_key": jwk(OTHER_X),
        "protocols": [NOISE],
    });
    let started = deployment.call(ALICE, "POST", "/sessions", &request).await;
    assert_eq!(started.status, 201, "{started:?}");

    let mut other = report(&code);
    other["tunnel"] = started.body["session"].clone();
    let answer = deployment.report(NODE, &other).await;

    assert_refused(&answer, 403, "not_your_tunnel", "a session");
}

#[tokio::test]
async fn a_node_that_aws_does_not_list_yet_is_told_to_try_again() {
    let deployment = Deployment::new().await;
    let code = deployment.code(ALICE, "home").await;

    let answer = deployment.report(NODE, &report(&code)).await;
    assert_refused(&answer, 503, "node_unknown", "not listed");
    assert_waits(&deployment, ALICE, "home", "not listed").await;

    deployment.faults.list_node(NODE, Some(&code.activation_id));
    let answer = deployment.report(NODE, &report(&code)).await;
    assert_eq!(answer.status, 200, "{answer:?}");
}

#[tokio::test]
async fn a_node_of_an_earlier_tunnel_of_the_same_name_is_refused() {
    let deployment = Deployment::new().await;
    // A box used the code, and never reported. Then the name was given away.
    let earlier = used(&deployment, ALICE, "home", NODE).await;
    deployment.clock.advance(LIFE);
    let code = used(&deployment, ALICE, "home", OTHER_NODE).await;
    assert_ne!(code.tunnel, earlier.tunnel);

    for (what, code) in [("its own", &earlier), ("the one that is there", &code)] {
        let answer = deployment.report(NODE, &report(code)).await;

        assert_refused(&answer, 403, "not_your_tunnel", what);
        assert_waits(&deployment, ALICE, "home", what).await;
    }
    let answer = deployment.report(OTHER_NODE, &report(&code)).await;
    assert_eq!(answer.status, 200, "{answer:?}");
    let answer = deployment.report(NODE, &report(&earlier)).await;
    assert_refused(&answer, 403, "not_your_tunnel", "after the other's");
}

#[tokio::test]
async fn a_code_that_was_used_in_time_is_good_however_late_the_report() {
    let deployment = Deployment::new().await;
    let code = used(&deployment, ALICE, "home", NODE).await;
    deployment.clock.advance(LIFE + Duration::from_secs(3600));
    assert_eq!(deployment.list(ALICE).await, Vec::<Value>::new());

    let answer = deployment.report(NODE, &report(&code)).await;

    assert_eq!(answer.status, 200, "{answer:?}");
    assert_eq!(
        deployment.list(ALICE).await,
        [json!({"name": "home", "mappings": []})]
    );
    let again = deployment.ask(ALICE, "home").await;
    assert_refused(&again, 409, "name_taken", "a tunnel that is registered");
}

#[tokio::test]
async fn a_node_reports_again_and_another_key_takes_the_place_of_the_first() {
    let deployment = Deployment::new().await;
    let code = used(&deployment, ALICE, "home", NODE).await;
    let first = deployment.report(NODE, &report(&code)).await;
    assert_eq!(first.status, 200, "{first:?}");
    // The table says whose tunnel it is now, so nothing of AWS's is asked.
    deployment
        .faults
        .set("DescribeInstanceInformation", Fault::Refused);

    let same = deployment.report(NODE, &report(&code)).await;
    assert_eq!(same, first);
    let mut other = report(&code);
    other["public_key"] = jwk(OTHER_X);
    other["protocols"] = json!(["of-a-later-release", NOISE]);
    let answer = deployment.report(NODE, &other).await;

    assert_eq!(answer.status, 200, "{answer:?}");
    let record = deployment.tunnel_record(ALICE, "home").await;
    assert_eq!(record.node_id(), Some(NODE));
    assert_eq!(
        serde_json::to_value(record.public_key).unwrap(),
        jwk(OTHER_X)
    );
    assert_eq!(
        serde_json::to_value(record.protocols).unwrap(),
        json!(["of-a-later-release", NOISE])
    );
}

#[tokio::test]
async fn a_report_that_aws_fails_is_unavailable_and_can_be_made_again() {
    let deployment = Deployment::new().await;
    let code = used(&deployment, ALICE, "home", NODE).await;
    for call in ["Query", "DescribeInstanceInformation", "UpdateItem SET"] {
        deployment.faults.set(call, Fault::Refused);

        let answer = deployment.report(NODE, &report(&code)).await;

        assert_refused(&answer, 503, "unavailable", call);
        assert!(!answer.body.to_string().contains(SECRET), "{answer:?}");
        deployment.faults.clear();
        assert_waits(&deployment, ALICE, "home", call).await;
    }
    // One whose answer is lost is made again.
    deployment.faults.set("UpdateItem SET", Fault::LostOnce);
    let answer = deployment.report(NODE, &report(&code)).await;
    assert_eq!(answer.status, 200, "{answer:?}");
}

#[tokio::test]
async fn what_no_agent_reports_is_refused() {
    let deployment = Deployment::new().await;
    let code = used(&deployment, ALICE, "home", NODE).await;
    let key = |x: &str| json!({"kty": "OKP", "crv": "X25519", "x": x});
    for (member, value) in [
        ("tunnel", Value::Null),
        ("tunnel", json!(1)),
        ("public_key", json!(TUNNEL_X)),
        ("public_key", key("AAAA")),
        ("protocols", json!([])),
        ("protocols", json!(vec![NOISE; 17])),
        ("protocols", json!([" "])),
    ] {
        let mut wrong = report(&code);
        wrong[member] = value.clone();
        let answer = deployment.report(NODE, &wrong).await;

        assert_refused(&answer, 400, "invalid_request", member);
        assert_waits(&deployment, ALICE, "home", member).await;
    }
}

#[tokio::test]
async fn a_report_whose_tunnel_became_another_meanwhile_changes_nothing() {
    let deployment = Deployment::new().await;
    let earlier = used(&deployment, ALICE, "home", NODE).await;
    deployment.faults.set("UpdateItem SET", Fault::HeldOnce);

    let report = report(&earlier);
    let (answer, code) = tokio::join!(deployment.report(NODE, &report), async {
        let held = timeout(Duration::from_secs(10), deployment.faults.reached());
        held.await.expect("the report is not written");
        // The name is free, and its owner gets another code.
        deployment.clock.advance(LIFE);
        let code = deployment.code(ALICE, "home").await;
        deployment.faults.release();
        code
    });

    assert_refused(&answer, 403, "not_your_tunnel", "another");
    let record = deployment.tunnel_record(ALICE, "home").await;
    assert_eq!(record.id, code.tunnel);
    assert_waits(&deployment, ALICE, "home", "another").await;
}
