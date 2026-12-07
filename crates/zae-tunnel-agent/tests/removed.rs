//! A tunnel that its owner removed through its broker, against recorded exchanges.

mod devices;
mod replay;

use devices::Device;
use replay::Aws;
use serde_json::json;
use zae_tunnel_agent::Event;

/// What AWS answers for a node that is deregistered.
fn deregistered(aws: &Aws) {
    let unknown = json!({"__type": "InvalidInstanceId", "message": "no such node"});
    aws.refuse("UpdateInstanceInformation", 400, unknown.clone());
    aws.refuse("RequestManagedInstanceRoleToken", 400, unknown);
}

/// What the broker answers for a tunnel that it does not have.
fn gone(aws: &Aws) {
    let gone = json!({"error": "not_your_tunnel", "message": "no such tunnel"});
    aws.refuse("POST report", 403, gone);
}

#[tokio::test]
async fn a_tunnel_removed_through_its_broker_is_stopped_once_aws_refuses_its_node() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    let node = a_device.register(&aws, "home").await;
    a_device.start(&aws);
    aws.until("it reports", |state| state.asked("POST report").len() == 1)
        .await;

    gone(&aws);
    deregistered(&aws);

    a_device
        .until(&aws, "home", |event| *event == Event::RemovedThroughBroker)
        .await;
    let asked = aws.state().asked("POST report").len();
    assert_eq!(asked, 2);
    // With the credentials that it had, since AWS gives the node no more.
    assert_eq!(aws.state().asked("POST report")[1].node, node);
    aws.until("its channel closes", |state| state.goodbyes == 1)
        .await;
    assert!(!a_device.home.path().join("tunnels/id-of-home").exists());
    a_device.stop().await;
    assert_eq!(
        a_device.events("home").last(),
        Some(&Event::RemovedThroughBroker)
    );
    aws.assert_as_recorded();
}

#[tokio::test]
async fn a_tunnel_whose_broker_has_it_runs_on_whatever_aws_refuses() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.start(&aws);
    aws.until("it reports", |state| state.asked("POST report").len() == 1)
        .await;

    deregistered(&aws);

    aws.until("it asks its broker", |state| {
        state.asked("POST report").len() > 1
    })
    .await;
    a_device
        .until(&aws, "home", |event| matches!(event, Event::Offline(_)))
        .await;
    a_device.stop().await;
    assert!(
        !a_device
            .events("home")
            .contains(&Event::RemovedThroughBroker)
    );
    assert!(a_device.home.path().join("tunnels/id-of-home").exists());
    aws.assert_as_recorded();
}

/// As a broker may answer before it lists a tunnel that is new.
#[tokio::test]
async fn a_tunnel_that_its_broker_never_took_a_report_of_is_not_taken_for_removed() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    gone(&aws);
    a_device.start(&aws);
    a_device
        .until(&aws, "home", |event| matches!(event, Event::NotReported(_)))
        .await;

    deregistered(&aws);

    a_device
        .until(&aws, "home", |event| matches!(event, Event::Offline(_)))
        .await;
    aws.until("its node is refused", |state| {
        state.asked("RequestManagedInstanceRoleToken").len() > 10
    })
    .await;
    a_device.stop().await;
    assert!(
        !a_device
            .events("home")
            .contains(&Event::RemovedThroughBroker)
    );
    assert!(a_device.home.path().join("tunnels/id-of-home").exists());
}

/// As after its owner removed it through its broker while its agent was stopped: a node
/// that AWS does not know asks its broker nothing.
#[tokio::test]
async fn a_tunnel_whose_node_aws_no_longer_knows_is_tried_on_and_the_way_out_is_said() {
    let aws = Aws::replay(&["register", "node-removed"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.start(&aws);

    let said = |event: &Event| {
        event
            .to_string()
            .contains("zae-tunnel delete broker.example/home")
    };
    a_device.until(&aws, "home", said).await;
    let asked = |state: &replay::Inner| state.asked("RequestManagedInstanceRoleToken").len();
    let before = asked(&aws.state());
    aws.until("it tries again", |state| asked(state) > before + 1)
        .await;
    a_device.stop().await;
    let events = a_device.events("home");
    assert!(matches!(events[0], Event::Offline(_)), "{events:?}");
    assert_eq!(
        events.iter().filter(|event| said(event)).count(),
        1,
        "{events:?}"
    );
    assert!(!events.contains(&Event::RemovedThroughBroker), "{events:?}");
    assert!(a_device.home.path().join("tunnels/id-of-home").exists());
    aws.assert_as_recorded();
}
