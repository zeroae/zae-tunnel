//! The node's key, which the agent changes when AWS asks for another, against recorded
//! exchanges.

mod boxes;
mod replay;

use std::{fs, path::PathBuf};

use boxes::Box;
use replay::{Aws, Inner};
use serde_json::json;
use zae_tunnel_agent::{Event, NodeKey, Registration};

const RECORDINGS: [&str; 4] = ["register", "online", "report", "key-changed"];

fn file(a_box: &Box) -> PathBuf {
    a_box
        .home
        .path()
        .join("tunnels/id-of-home/registration.json")
}

fn kept(a_box: &Box) -> Registration {
    serde_json::from_slice(&fs::read(file(a_box)).unwrap()).unwrap()
}

fn keep(a_box: &Box, registration: &Registration) {
    fs::write(file(a_box), serde_json::to_vec(registration).unwrap()).unwrap();
}

fn public(private: &str) -> String {
    NodeKey::parse(private).unwrap().public()
}

/// How many times the node was given credentials since it asked for this.
fn given_since(what: &'static str) -> impl Fn(&Inner) -> usize {
    move |state| {
        let asked = state.asked.iter().position(|it| it.what == what);
        let after = asked.map(|at| &state.asked[at..]).unwrap_or_default();
        let given = after
            .iter()
            .filter(|it| it.what == "RequestManagedInstanceRoleToken");
        given.count()
    }
}

#[tokio::test]
async fn a_node_makes_a_new_key_when_aws_asks_and_runs_on_with_it() {
    let aws = Aws::replay(&RECORDINGS).await;
    let mut a_box = Box::new();
    let node = a_box.register(&aws, "home").await;
    let before = kept(&a_box);
    // So that it asks again soon, with whichever key it has.
    aws.credentials_hold(2);
    aws.ask_for_another_key();

    a_box.start(&aws);
    a_box
        .until(&aws, "home", |event| *event == Event::KeyChanged)
        .await;
    a_box
        .until(&aws, "home", |event| *event == Event::Online)
        .await;
    let since = given_since("UpdateManagedInstancePublicKey");
    aws.until("credentials with the new key", |state| since(state) >= 2)
        .await;
    a_box.stop().await;

    // AWS took it from the node, whose old key signed the call, and the stand-in takes
    // only the new one now.
    aws.assert_as_recorded();
    let state = aws.state();
    let changes = state.asked("UpdateManagedInstancePublicKey");
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].node, node);
    assert_eq!(changes[0].body["NewPublicKeyType"], "Rsa");
    let after = kept(&a_box);
    assert_ne!(after.private_key, before.private_key);
    assert_eq!(after.next_private_key, None);
    assert_eq!(changes[0].body["NewPublicKey"], public(&after.private_key));
    // With no new registration, and no restart.
    assert_eq!(state.asked("RegisterManagedInstance").len(), 1);
    assert_eq!(state.asked("GET control-channel").len(), 1);
    assert_eq!(after.instance_id, node);
    drop(state);
    let events = a_box.events("home");
    let changed = events.iter().filter(|it| **it == Event::KeyChanged);
    assert_eq!(changed.count(), 1, "{events:?}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(file(&a_box)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[tokio::test]
async fn a_stop_after_aws_took_the_new_key_and_before_the_agent_heard_leaves_it() {
    let aws = Aws::replay(&RECORDINGS).await;
    let mut a_box = Box::new();
    let node = a_box.register(&aws, "home").await;
    let before = kept(&a_box);
    // AWS takes it, and its answer never comes.
    aws.ignore("UpdateManagedInstancePublicKey");
    aws.ask_for_another_key();
    a_box.start(&aws);
    aws.until("the change", |state| {
        !state.asked("UpdateManagedInstancePublicKey").is_empty()
    })
    .await;
    a_box.stop().await;
    let stopped = kept(&a_box);
    assert_eq!(stopped.private_key, before.private_key);
    let next = stopped
        .next_private_key
        .clone()
        .expect("the new key is kept");

    aws.recover();
    a_box.start(&aws);
    a_box
        .until(&aws, "home", |event| *event == Event::Online)
        .await;
    aws.until("the node is online", |state| state.online.contains(&node))
        .await;
    a_box.stop().await;

    aws.assert_as_recorded();
    let after = kept(&a_box);
    assert_eq!(after.private_key, next);
    assert_eq!(after.next_private_key, None);
}

#[tokio::test]
async fn a_stop_after_the_new_key_is_kept_and_before_aws_is_told_leaves_the_old_one() {
    let aws = Aws::replay(&RECORDINGS).await;
    let mut a_box = Box::new();
    let node = a_box.register(&aws, "home").await;
    let before = kept(&a_box);
    // As a run that stopped there left it.
    let made = NodeKey::generate();
    aws.never_took(&made.public());
    keep(
        &a_box,
        &Registration {
            next_private_key: Some(made.private()),
            ..before.clone()
        },
    );

    a_box.start(&aws);
    a_box
        .until(&aws, "home", |event| *event == Event::Online)
        .await;
    aws.until("the node is online", |state| state.online.contains(&node))
        .await;
    a_box.stop().await;

    aws.assert_as_recorded();
    assert_eq!(kept(&a_box), before);
    assert!(
        aws.state()
            .asked("UpdateManagedInstancePublicKey")
            .is_empty()
    );
}

#[tokio::test]
async fn a_new_key_that_aws_refuses_is_told_of_and_the_node_keeps_its_own() {
    let aws = Aws::replay(&RECORDINGS).await;
    let mut a_box = Box::new();
    a_box.register(&aws, "home").await;
    let before = kept(&a_box);
    let refusal = json!({"__type": "ValidationException", "Message": "no"});
    aws.refuse("UpdateManagedInstancePublicKey", 400, refusal);
    aws.credentials_hold(2);
    aws.ask_for_another_key();

    a_box.start(&aws);
    a_box
        .until(&aws, "home", |event| {
            matches!(event, Event::KeyNotChanged(zae_tunnel_agent::Error::Refused { kind, .. }) if kind == "ValidationException")
        })
        .await;
    let since = given_since("UpdateManagedInstancePublicKey");
    aws.until("credentials with the old key", |state| since(state) >= 2)
        .await;
    a_box
        .until(&aws, "home", |event| *event == Event::Online)
        .await;
    a_box.stop().await;

    aws.assert_as_recorded();
    assert_eq!(kept(&a_box), before);
}
