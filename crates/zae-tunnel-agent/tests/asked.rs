//! What the tunnel's owner asks of its services from elsewhere, which its broker hands the
//! agent in the answer to a report, and what the device decides of it (ADR 0002, decision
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
