//! Removing a tunnel at its device, against recorded exchanges.

mod devices;
mod replay;

use devices::Device;
use replay::Aws;
use serde_json::json;
use zae_tunnel_agent::{Error, Event, UnregisterError, Unregistered, unregister};

#[tokio::test]
async fn a_tunnel_removed_at_its_device_is_removed_through_its_broker_and_its_files_go() {
    let aws = Aws::replay(&["register", "online", "report", "deregister"]).await;
    let mut a_device = Device::new();
    let node = a_device.register(&aws, "home").await;
    a_device.register(&aws, "desk").await;
    a_device.start(&aws);
    aws.until("both are online", |state| state.online.len() == 2)
        .await;

    let removed = unregister("home", &a_device.tunnels, &aws.remote()).await;

    let removed = removed.unwrap();
    assert!(
        matches!(removed, Unregistered::ThroughBroker(_)),
        "{removed:?}"
    );
    assert_eq!(removed.registration().name.as_str(), "home");
    let asked = aws.state().asked("POST deregister").len();
    assert_eq!(asked, 1);
    let asked = aws.state().asked("POST deregister")[0].clone();
    assert_eq!(asked.body, json!({"tunnel": "id-of-home"}));
    assert_eq!(asked.node, node);
    let tunnels = a_device.home.path().join("tunnels");
    assert!(!tunnels.join("id-of-home").exists());
    assert!(tunnels.join("id-of-desk/registration.json").exists());
    // The agent that runs serves it no more.
    a_device
        .until(&aws, "home", |event| *event == Event::Removed)
        .await;
    aws.until("its channel closes", |state| state.goodbyes == 1)
        .await;
    assert_eq!(aws.state().online.len(), 1);
    a_device.stop().await;
    aws.assert_as_recorded();
}

#[tokio::test]
async fn a_tunnel_that_its_broker_did_not_remove_stays_and_one_it_removed_goes() {
    let aws = Aws::replay(&["register", "online", "report", "deregister"]).await;
    let a_device = Device::new();
    a_device.register(&aws, "home").await;
    let registration = a_device
        .home
        .path()
        .join("tunnels/id-of-home/registration.json");
    aws.refuse(
        "POST deregister",
        503,
        json!({"error": "unavailable", "message": "no"}),
    );

    let error = unregister("home", &a_device.tunnels, &aws.remote()).await;

    let error = error.unwrap_err();
    assert!(
        matches!(error, UnregisterError::Broker(Error::Unreachable(_))),
        "{error}"
    );
    assert!(registration.exists());

    // Removed through the broker already, by its owner.
    let gone = json!({"error": "not_your_tunnel", "message": "no such tunnel"});
    aws.refuse("POST deregister", 403, gone);
    unregister("home", &a_device.tunnels, &aws.remote())
        .await
        .unwrap();
    assert!(!registration.exists());

    let error = unregister("home", &a_device.tunnels, &aws.remote()).await;
    assert!(matches!(error, Err(UnregisterError::Find(_))), "{error:?}");
}

/// As after its owner removed it through its broker while its agent was stopped.
#[tokio::test]
async fn a_tunnel_whose_node_aws_no_longer_knows_goes_from_its_device_without_its_broker() {
    let aws = Aws::replay(&["register", "node-removed"]).await;
    let a_device = Device::new();
    a_device.register(&aws, "home").await;
    let tunnel = a_device.home.path().join("tunnels/id-of-home");

    let removed = unregister("home", &a_device.tunnels, &aws.remote()).await;

    let removed = removed.unwrap();
    assert!(
        matches!(removed, Unregistered::NodeUnknown(_)),
        "{removed:?}"
    );
    assert_eq!(removed.registration().name.as_str(), "home");
    assert!(aws.state().asked("POST deregister").is_empty());
    assert!(!tunnel.exists());
    aws.assert_as_recorded();
}

#[tokio::test]
async fn a_tunnel_is_kept_when_what_is_refused_is_not_its_nodes_own_key() {
    let denied = json!({"__type": "AccessDeniedException", "message": "not authorized"});
    let unknown = json!({"__type": "InvalidInstanceId", "message": "no such node"});
    for (what, refusal) in [
        // Its broker's word, with credentials that AWS gave.
        ("POST deregister", denied),
        ("RequestManagedInstanceRoleToken", unknown),
    ] {
        let aws = Aws::replay(&["register", "online"]).await;
        let a_device = Device::new();
        a_device.register(&aws, "home").await;
        let registration = a_device
            .home
            .path()
            .join("tunnels/id-of-home/registration.json");
        aws.refuse(what, 400, refusal);

        let error = unregister("home", &a_device.tunnels, &aws.remote()).await;

        let error = error.unwrap_err();
        assert!(
            matches!(error, UnregisterError::Broker(_)),
            "{what} {error}"
        );
        assert!(registration.exists(), "{what}");
    }
}

#[tokio::test]
async fn a_tunnel_removed_at_its_device_makes_no_new_key_whatever_aws_asks() {
    let aws = Aws::replay(&["register", "online", "report", "deregister", "key-changed"]).await;
    let a_device = Device::new();
    a_device.register(&aws, "home").await;
    aws.ask_for_another_key();

    let removed = unregister("home", &a_device.tunnels, &aws.remote()).await;

    assert!(
        matches!(removed, Ok(Unregistered::ThroughBroker(_))),
        "{removed:?}"
    );
    // Its node's key is changed by the agent that runs it alone.
    assert!(
        aws.state()
            .asked("UpdateManagedInstancePublicKey")
            .is_empty()
    );
    aws.assert_as_recorded();
}
