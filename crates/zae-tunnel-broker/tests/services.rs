//! What a tunnel's owner asks of its services from elsewhere, which the broker keeps and
//! hands to the tunnel's agent, and what the agent answers (ADR-0001-002, decision 10; spec
//! #151, decisions 21 and 22): the handler, with its AWS clients pointed at AWS's emulator.
#![cfg(target_os = "linux")]

mod emulator;
#[allow(dead_code)]
mod faults;
mod gateway;

use std::time::Duration;

use emulator::{Answer, Deployment, NOISE, TUNNEL_X, jwk};
use gateway::{event, node_identity};
use serde_json::{Value, json};
use zae_tunnel_types::{Asked, RegistrationCode};

/// The life of a registration code here.
const LIFE: Duration = Duration::from_secs(600);

/// Two people, by their Cognito user ids.
const ALICE: &str = "11111111-2222-3333-4444-555555555555";
const BOB: &str = "66666666-7777-8888-9999-000000000000";

/// The device of Alice's tunnel, by the id AWS gave its node.
const NODE: &str = "mi-0123456789abcdef0";

/// The broker's addresses, as the deployment is set.
const ADDRESSES: [&str; 2] = [
    "https://abcde12345.execute-api.us-east-1.amazonaws.com",
    "https://broker.example",
];

/// A tunnel whose device has reported it, with no services.
async fn registered(deployment: &Deployment, person: &str, name: &str) -> RegistrationCode {
    let code = deployment.code(person, name).await;
    deployment.faults.list_node(NODE, Some(&code.activation_id));
    let answer = deployment.report(NODE, &report(&code, &[], &[], 1)).await;
    assert_eq!(answer.status, 200, "{answer:?}");
    code
}

/// What the tunnel's agent reports, with these services and these answers to what was
/// asked.
fn report(code: &RegistrationCode, services: &[Value], answered: &[Value], sent: u64) -> Value {
    let mut report = json!({
        "tunnel": code.tunnel,
        "public_key": jwk(TUNNEL_X),
        "protocols": [NOISE],
        "services": services,
        "sent": sent,
    });
    if !answered.is_empty() {
        report["answered"] = json!(answered);
    }
    report
}

/// An add of a service, as the owner asks for it.
fn add(tunnel: &str, name: &str, port: u16) -> Value {
    json!({"tunnel": tunnel, "change": "add", "name": name, "host": "127.0.0.1", "port": port})
}

async fn ask(deployment: &Deployment, person: &str, body: &Value) -> Answer {
    deployment.call(person, "POST", "/services", body).await
}

/// A person's one tunnel, as it is listed.
async fn listed(deployment: &Deployment, person: &str) -> Value {
    let [tunnel] = &deployment.list(person).await[..] else {
        panic!("not one tunnel");
    };
    tunnel.clone()
}

#[tokio::test]
async fn the_owner_asks_for_a_service_and_the_tunnels_agent_is_handed_it_and_answers() {
    let deployment = Deployment::new().await;
    let code = registered(&deployment, ALICE, "home").await;

    let asked = ask(&deployment, ALICE, &add("home", "web", 8080)).await;

    assert_eq!(asked.status, 202, "{asked:?}");
    let id = asked.body["id"].as_str().expect("no id").to_owned();
    let web = json!({"id": id, "change": "add", "name": "web", "host": "127.0.0.1", "port": 8080});
    let mut answered_body = web.clone();
    answered_body["tunnel"] = json!("home");
    assert_eq!(asked.body, answered_body);
    // Its owner sees it asked, and nothing added.
    assert_eq!(
        listed(&deployment, ALICE).await,
        json!({"name": "home", "online": true, "services": [], "asked": [web]})
    );
    // The agent is handed it at its next report, and again until it answers.
    for sent in [2, 3] {
        let answer = deployment
            .report(NODE, &report(&code, &[], &[], sent))
            .await;
        assert_eq!(answer.status, 200, "{answer:?}");
        assert_eq!(
            answer.body,
            json!({"lowest_agent_version": "0.1.0", "addresses": ADDRESSES, "asked": [web]})
        );
    }

    let added = json!({"name": "web", "host": "127.0.0.1", "port": 8080, "added": "elsewhere"});
    let taken = json!({"id": id, "outcome": "taken"});
    let answer = deployment
        .report(
            NODE,
            &report(&code, std::slice::from_ref(&added), &[taken], 4),
        )
        .await;

    assert_eq!(answer.status, 200, "{answer:?}");
    // Nothing is left to hand it.
    assert_eq!(
        answer.body,
        json!({"lowest_agent_version": "0.1.0", "addresses": ADDRESSES})
    );
    let mut web_taken = web.clone();
    web_taken["answer"] = json!({"outcome": "taken"});
    assert_eq!(
        listed(&deployment, ALICE).await,
        json!({"name": "home", "online": true, "services": [added], "asked": [web_taken]})
    );

    // One that the device refuses says why.
    let ssh = ask(&deployment, ALICE, &add("home", "ssh", 22)).await;
    let ssh_id = ssh.body["id"].as_str().unwrap().to_owned();
    assert_ne!(ssh_id, id);
    let refused = json!({
        "id": ssh_id,
        "outcome": "refused",
        "refusal": "not_allowed",
        "reason": "127.0.0.1:22 is not a target that the device allows",
    });
    let answer = deployment
        .report(
            NODE,
            &report(&code, std::slice::from_ref(&added), &[refused], 5),
        )
        .await;
    assert_eq!(answer.status, 200, "{answer:?}");
    assert_eq!(answer.body.get("asked"), None, "{answer:?}");
    let asked = &listed(&deployment, ALICE).await["asked"];
    assert_eq!(
        asked[1]["answer"],
        json!({
            "outcome": "refused",
            "refusal": "not_allowed",
            "reason": "127.0.0.1:22 is not a target that the device allows",
        })
    );
}

#[tokio::test]
async fn only_the_tunnels_owner_signed_in_asks_for_a_service() {
    let deployment = Deployment::new().await;
    let code = registered(&deployment, ALICE, "home").await;
    // Bob has a tunnel of the same name.
    deployment.code(BOB, "home").await;

    let bobs = ask(&deployment, BOB, &add("home", "web", 8080)).await;

    // His own has no device yet.
    assert_eq!(bobs.status, 409, "{bobs:?}");
    assert_eq!(bobs.body["error"], "tunnel_offline");
    let none = ask(&deployment, BOB, &add("nas", "web", 8080)).await;
    assert_eq!(none.status, 404, "{none:?}");
    assert_eq!(none.body["error"], "no_such_tunnel");
    // Nobody signed in, and the node of the tunnel's device, which signs with AWS.
    let mut nobody = event(
        "nobody",
        "POST",
        "/services",
        &add("home", "web", 80).to_string(),
    );
    nobody["requestContext"]
        .as_object_mut()
        .unwrap()
        .remove("authorizer");
    let nobody = deployment.event(&nobody).await;
    assert_eq!(nobody.status, 401, "{nobody:?}");
    let node = format!("{}{NODE}", node_identity(&deployment.node_role));
    let node = deployment
        .signed(&node, "/services", &add("home", "web", 80))
        .await;
    assert_eq!(node.status, 401, "{node:?}");
    // Nothing of it is asked of Alice's tunnel.
    assert_eq!(listed(&deployment, ALICE).await.get("asked"), None);
    let answer = deployment.report(NODE, &report(&code, &[], &[], 2)).await;
    assert_eq!(answer.body.get("asked"), None, "{answer:?}");
}

#[tokio::test]
async fn plain_access_and_what_is_no_service_are_refused_before_anything_is_asked() {
    let deployment = Deployment::new().await;
    registered(&deployment, ALICE, "home").await;
    let mut plain = add("home", "web", 8080);
    plain["plain_access"] = json!(true);

    let refused = ask(&deployment, ALICE, &plain).await;

    assert_eq!(refused.status, 400, "{refused:?}");
    assert_eq!(refused.body["error"], "invalid_request");
    assert!(
        refused.body["message"]
            .as_str()
            .unwrap()
            .contains("plain access is set at the tunnel's device alone"),
        "{refused:?}"
    );
    for body in [
        json!({"tunnel": "home", "change": "add", "name": "Web", "host": "127.0.0.1", "port": 80}),
        json!({"tunnel": "home", "change": "add", "name": "web", "host": "a/b", "port": 80}),
        json!({"tunnel": "home", "change": "add", "name": "web", "host": "127.0.0.1", "port": 0}),
        json!({"tunnel": "home", "change": "plain", "name": "web"}),
        json!({"tunnel": "home", "name": "web", "host": "127.0.0.1", "port": 80}),
    ] {
        let refused = ask(&deployment, ALICE, &body).await;
        assert_eq!(refused.status, 400, "{body}: {refused:?}");
        assert_eq!(refused.body["error"], "invalid_request", "{body}");
    }
    assert_eq!(listed(&deployment, ALICE).await.get("asked"), None);
}

#[tokio::test]
async fn a_tunnel_keeps_so_many_requests_and_lets_answered_ones_go_first() {
    let deployment = Deployment::new().await;
    let code = registered(&deployment, ALICE, "home").await;
    const MOST: u16 = Asked::MOST as u16;
    let mut ids = Vec::new();
    for port in 1..=MOST {
        let asked = ask(&deployment, ALICE, &add("home", &format!("s{port}"), port)).await;
        assert_eq!(asked.status, 202, "{asked:?}");
        ids.push(asked.body["id"].as_str().unwrap().to_owned());
    }

    let past = ask(&deployment, ALICE, &add("home", "one-more", MOST + 1)).await;

    assert_eq!(past.status, 429, "{past:?}");
    assert_eq!(past.body["error"], "cap_reached");
    assert!(past.body["retry_after"].is_u64(), "{past:?}");
    // Once the device has answered one, it makes room.
    let taken = json!({"id": ids[0], "outcome": "taken"});
    let answer = deployment
        .report(NODE, &report(&code, &[], &[taken], 2))
        .await;
    assert_eq!(answer.status, 200, "{answer:?}");
    let left = answer.body["asked"].as_array().unwrap().len();
    assert_eq!(left, Asked::MOST - 1);
    let room = ask(&deployment, ALICE, &add("home", "one-more", MOST + 1)).await;
    assert_eq!(room.status, 202, "{room:?}");
    let asked = listed(&deployment, ALICE).await["asked"].clone();
    let asked: Vec<_> = asked
        .as_array()
        .unwrap()
        .iter()
        .map(|it| it["name"].clone())
        .collect();
    assert_eq!(asked.len(), Asked::MOST);
    assert_eq!(asked[0], "s2");
    assert_eq!(asked[Asked::MOST - 1], "one-more");
}

#[tokio::test]
async fn the_owner_asks_for_another_target_and_a_removal_and_the_agent_is_handed_both() {
    let deployment = Deployment::new().await;
    let code = registered(&deployment, ALICE, "home").await;
    let set = json!({"tunnel": "home", "change": "set", "name": "web", "host": "127.0.0.1", "port": 3000});
    let remove = json!({"tunnel": "home", "change": "remove", "name": "web"});

    let set = ask(&deployment, ALICE, &set).await;
    let remove = ask(&deployment, ALICE, &remove).await;

    assert_eq!(set.status, 202, "{set:?}");
    assert_eq!(remove.status, 202, "{remove:?}");
    let set_id = set.body["id"].as_str().unwrap().to_owned();
    let remove_id = remove.body["id"].as_str().unwrap().to_owned();
    assert_eq!(
        remove.body,
        json!({"id": remove_id, "tunnel": "home", "change": "remove", "name": "web"})
    );
    let handed = json!([
        {"id": set_id, "change": "set", "name": "web", "host": "127.0.0.1", "port": 3000},
        {"id": remove_id, "change": "remove", "name": "web"},
    ]);
    // The broker decides nothing of them: the device has no service web, and it is handed
    // both, in the order they were asked.
    let answer = deployment.report(NODE, &report(&code, &[], &[], 2)).await;
    assert_eq!(answer.status, 200, "{answer:?}");
    assert_eq!(answer.body["asked"], handed);
    assert_eq!(listed(&deployment, ALICE).await["asked"], handed);

    let refused = json!({
        "id": set_id,
        "outcome": "refused",
        "refusal": "no_such_service",
        "reason": "the tunnel has no service web",
    });
    let answer = deployment
        .report(NODE, &report(&code, &[], &[refused], 3))
        .await;
    assert_eq!(answer.status, 200, "{answer:?}");
    assert_eq!(answer.body["asked"], json!([handed[1]]));
    let asked = &listed(&deployment, ALICE).await["asked"];
    assert_eq!(
        asked[0]["answer"],
        json!({
            "outcome": "refused",
            "refusal": "no_such_service",
            "reason": "the tunnel has no service web",
        })
    );
}

#[tokio::test]
async fn only_the_tunnels_owner_asks_for_another_target_or_a_removal() {
    let deployment = Deployment::new().await;
    let code = registered(&deployment, ALICE, "home").await;
    let set = |tunnel: &str| json!({"tunnel": tunnel, "change": "set", "name": "web", "host": "127.0.0.1", "port": 3000});
    let remove = |tunnel: &str| json!({"tunnel": tunnel, "change": "remove", "name": "web"});

    for body in [set("home"), remove("home")] {
        // Bob has no tunnel home.
        let bobs = ask(&deployment, BOB, &body).await;
        assert_eq!(bobs.status, 404, "{body}: {bobs:?}");
        assert_eq!(bobs.body["error"], "no_such_tunnel");
        // Nor does the node of its device, which signs with AWS.
        let node = format!("{}{NODE}", node_identity(&deployment.node_role));
        let node = deployment.signed(&node, "/services", &body).await;
        assert_eq!(node.status, 401, "{body}: {node:?}");
        let mut nobody = event("nobody", "POST", "/services", &body.to_string());
        nobody["requestContext"]
            .as_object_mut()
            .unwrap()
            .remove("authorizer");
        let nobody = deployment.event(&nobody).await;
        assert_eq!(nobody.status, 401, "{body}: {nobody:?}");
    }
    // Plain access is refused with another target as with an add, and a removal carries no
    // target.
    let mut plain = set("home");
    plain["plain_access"] = json!(false);
    let plain = ask(&deployment, ALICE, &plain).await;
    assert_eq!(plain.status, 400, "{plain:?}");
    assert_eq!(plain.body["error"], "invalid_request");
    let mut plain = remove("home");
    plain["plain_access"] = json!(false);
    let plain = ask(&deployment, ALICE, &plain).await;
    assert_eq!(plain.status, 400, "{plain:?}");
    let no_target = json!({"tunnel": "home", "change": "set", "name": "web"});
    let no_target = ask(&deployment, ALICE, &no_target).await;
    assert_eq!(no_target.status, 400, "{no_target:?}");
    assert_eq!(listed(&deployment, ALICE).await.get("asked"), None);
    let answer = deployment.report(NODE, &report(&code, &[], &[], 2)).await;
    assert_eq!(answer.body.get("asked"), None, "{answer:?}");
}
