//! What the tunnel's owner asks of its services from elsewhere, which its broker hands the
//! agent in the answer to a report, and what the device decides of it (ADR-0001-002, decision
//! 10; spec #151, decision 22), against recorded exchanges.

mod devices;
mod replay;

use std::time::Duration;

use devices::{Device, settings};
use replay::Aws;
use serde_json::{Value, json};
use zae_tunnel_agent::Settings;

/// An add of a service, as the broker hands it.
fn add(id: &str, name: &str, port: u16) -> Value {
    json!({"id": id, "change": "add", "name": name, "host": "127.0.0.1", "port": port})
}

/// The services of the tunnel's last report.
fn last_reported(aws: &Aws) -> Value {
    let state = aws.state();
    let reports = state.asked("POST report");
    reports
        .last()
        .map(|it| it.body["services"].clone())
        .unwrap()
}

#[tokio::test]
async fn the_agent_adds_a_service_to_a_target_the_device_allows_and_says_it_took_it() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device
        .list("home")
        .allow(&"8080".parse().unwrap())
        .unwrap();
    aws.ask(add("asked-1", "web", 8080));

    a_device.start(&aws);

    aws.until("it answers", |state| !state.answers.is_empty())
        .await;
    let web = json!({"name": "web", "host": "127.0.0.1", "port": 8080, "added": "elsewhere"});
    aws.until("it reports the service", |state| {
        let reports = state.asked("POST report");
        reports
            .last()
            .is_some_and(|it| it.body["services"] == json!([web]))
    })
    .await;
    a_device.stop().await;
    aws.assert_as_recorded();
    assert_eq!(
        aws.state().answers,
        [json!({"id": "asked-1", "outcome": "taken"})]
    );
    // The device's own list has it, as added from elsewhere.
    let list = a_device.list("home").read().unwrap();
    let service = list.get("web").unwrap();
    assert_eq!(
        service.to_string(),
        "web  127.0.0.1:8080  added from elsewhere"
    );
}

#[tokio::test]
async fn the_device_refuses_a_target_it_does_not_allow_a_name_it_has_and_plain_access() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.add("home", "db", "5432");
    let list = a_device.list("home");
    list.allow(&"8080".parse().unwrap()).unwrap();
    list.allow(&"5432".parse().unwrap()).unwrap();
    let mut plain = add("asked-3", "web", 8080);
    plain["plain_access"] = json!(true);
    for asked in [add("asked-1", "ssh", 22), add("asked-2", "db", 8080), plain] {
        aws.ask(asked);
    }

    a_device.start(&aws);

    aws.until("it answers all", |state| state.answers.len() == 3)
        .await;
    a_device.stop().await;
    aws.assert_as_recorded();
    assert_eq!(
        aws.state().answers,
        [
            json!({
                "id": "asked-1",
                "outcome": "refused",
                "refusal": "not_allowed",
                "reason": "127.0.0.1:22 is not a target that the device allows to be added \
                           from elsewhere",
            }),
            json!({
                "id": "asked-2",
                "outcome": "refused",
                "refusal": "name_taken",
                "reason": "the tunnel has a service db already, set on the device",
            }),
            json!({
                "id": "asked-3",
                "outcome": "refused",
                "refusal": "plain_access",
                "reason": "plain access is set at the tunnel's device alone",
            }),
        ]
    );
    // Nothing is changed.
    let db = json!({"name": "db", "host": "127.0.0.1", "port": 5432});
    assert_eq!(last_reported(&aws), json!([db]));
    let names: Vec<_> = list
        .read()
        .unwrap()
        .iter()
        .map(|it| it.to_string())
        .collect();
    assert_eq!(names, ["db  127.0.0.1:5432"]);
}

#[tokio::test]
async fn a_running_agent_looks_for_what_was_asked_though_nothing_changed_on_the_device() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device
        .list("home")
        .allow(&"8080".parse().unwrap())
        .unwrap();
    let asks_often = Settings {
        ask: Duration::from_millis(200),
        ..settings()
    };
    a_device.start_on(aws.remote(), asks_often);
    aws.until("it reports", |state| !state.asked("POST report").is_empty())
        .await;

    aws.ask(add("asked-1", "web", 8080));

    aws.until("it answers", |state| !state.answers.is_empty())
        .await;
    a_device.stop().await;
    aws.assert_as_recorded();
    assert_eq!(
        aws.state().answers,
        [json!({"id": "asked-1", "outcome": "taken"})]
    );
}

#[tokio::test]
async fn a_change_taken_before_its_answer_was_recorded_is_taken_again_and_added_once() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    let list = a_device.list("home");
    list.allow(&"8080".parse().unwrap()).unwrap();
    // As after a run that took it and stopped before the broker had its answer.
    let mut web = devices::service_at("web", "8080");
    web.added = zae_tunnel_types::Added::Elsewhere;
    list.change(|all| all.add(web)).unwrap();
    aws.ask(add("asked-1", "web", 8080));

    a_device.start(&aws);

    aws.until("it answers", |state| !state.answers.is_empty())
        .await;
    a_device.stop().await;
    assert_eq!(
        aws.state().answers,
        [json!({"id": "asked-1", "outcome": "taken"})]
    );
    assert_eq!(list.read().unwrap().len(), 1);
}

/// Another target for a service, as the broker hands it.
fn set(id: &str, name: &str, port: u16) -> Value {
    json!({"id": id, "change": "set", "name": name, "host": "127.0.0.1", "port": port})
}

/// A removal of a service, as the broker hands it.
fn remove(id: &str, name: &str) -> Value {
    json!({"id": id, "change": "remove", "name": name})
}

/// A service added from elsewhere, as the device's list has it.
fn from_elsewhere(name: &str, target: &str) -> zae_tunnel_types::Service {
    let mut service = devices::service_at(name, target);
    service.added = zae_tunnel_types::Added::Elsewhere;
    service
}

/// The services of a tunnel's own list, each as it is said.
fn said(list: &zae_tunnel_agent::OwnList) -> Vec<String> {
    let all = list.read().unwrap();
    all.iter().map(|it| it.to_string()).collect()
}

#[tokio::test]
async fn the_agent_changes_and_removes_services_that_were_added_from_elsewhere() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    let list = a_device.list("home");
    for target in ["8080", "3000"] {
        list.allow(&target.parse().unwrap()).unwrap();
    }
    list.change(|all| all.add(from_elsewhere("web", "8080")))
        .unwrap();
    list.change(|all| all.add(from_elsewhere("old", "8080")))
        .unwrap();
    aws.ask(set("asked-1", "web", 3000));
    aws.ask(remove("asked-2", "old"));

    a_device.start(&aws);

    aws.until("it answers both", |state| state.answers.len() == 2)
        .await;
    let web = json!({"name": "web", "host": "127.0.0.1", "port": 3000, "added": "elsewhere"});
    aws.until("it reports what it changed", |state| {
        let reports = state.asked("POST report");
        reports
            .last()
            .is_some_and(|it| it.body["services"] == json!([web]))
    })
    .await;
    a_device.stop().await;
    aws.assert_as_recorded();
    assert_eq!(
        aws.state().answers,
        [
            json!({"id": "asked-1", "outcome": "taken"}),
            json!({"id": "asked-2", "outcome": "taken"}),
        ]
    );
    assert_eq!(said(&list), ["web  127.0.0.1:3000  added from elsewhere"]);
}

#[tokio::test]
async fn the_device_alone_changes_and_removes_what_was_set_on_it_and_allows_the_targets() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.add("home", "db", "5432");
    let list = a_device.list("home");
    for target in ["8080", "5432"] {
        list.allow(&target.parse().unwrap()).unwrap();
    }
    list.change(|all| all.add(from_elsewhere("web", "8080")))
        .unwrap();
    let mut plain = set("asked-6", "web", 8080);
    plain["plain_access"] = json!(false);
    for asked in [
        set("asked-1", "db", 8080),
        remove("asked-2", "db"),
        set("asked-3", "web", 22),
        set("asked-4", "nas", 8080),
        remove("asked-5", "nas"),
        plain,
    ] {
        aws.ask(asked);
    }

    a_device.start(&aws);

    aws.until("it answers all", |state| state.answers.len() == 6)
        .await;
    a_device.stop().await;
    aws.assert_as_recorded();
    let refused = |id: &str, refusal: &str, reason: &str| json!({"id": id, "outcome": "refused", "refusal": refusal, "reason": reason});
    assert_eq!(
        aws.state().answers,
        [
            refused(
                "asked-1",
                "set_on_device",
                "db was set on the device, which alone changes it"
            ),
            refused(
                "asked-2",
                "set_on_device",
                "db was set on the device, which alone removes it"
            ),
            refused(
                "asked-3",
                "not_allowed",
                "127.0.0.1:22 is not a target that the device allows to be added from elsewhere"
            ),
            refused(
                "asked-4",
                "no_such_service",
                "the tunnel has no service nas"
            ),
            refused(
                "asked-5",
                "no_such_service",
                "the tunnel has no service nas"
            ),
            refused(
                "asked-6",
                "plain_access",
                "plain access is set at the tunnel's device alone"
            ),
        ]
    );
    // Nothing is changed.
    assert_eq!(
        said(&list),
        [
            "db  127.0.0.1:5432",
            "web  127.0.0.1:8080  added from elsewhere"
        ]
    );
}

#[tokio::test]
async fn a_service_from_elsewhere_with_plain_access_has_its_target_changed_at_the_device_alone() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    let list = a_device.list("home");
    for target in ["8080", "3000"] {
        list.allow(&target.parse().unwrap()).unwrap();
    }
    list.change(|all| all.add(from_elsewhere("web", "8080")))
        .unwrap();
    // A person at the device turned plain access to it on, for its target.
    a_device.plain_access("home", "web");
    aws.ask(set("asked-1", "web", 3000));
    aws.ask(remove("asked-2", "web"));

    a_device.start(&aws);

    aws.until("it answers both", |state| state.answers.len() == 2)
        .await;
    a_device.stop().await;
    aws.assert_as_recorded();
    assert_eq!(
        aws.state().answers,
        [
            json!({
                "id": "asked-1",
                "outcome": "refused",
                "refusal": "plain_access",
                "reason": "plain access to web is on, as the device set it for its target, \
                           which is changed at the device alone",
            }),
            // To remove it lowers nothing, and its plain access goes with it.
            json!({"id": "asked-2", "outcome": "taken"}),
        ]
    );
    assert!(said(&list).is_empty());
    assert!(list.read_plain().unwrap().is_empty());
}
