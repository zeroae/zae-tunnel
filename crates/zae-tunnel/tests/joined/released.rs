//! The agent of release 0.1.1, as crates.io has it, on a device that has not updated, at a
//! broker of this release (spec #360, decisions 44 and 60). It runs against the agent
//! crate's replay of AWS's services, which serves each of the broker's addresses too.
//!
//! A broker at an issuer outside the deployment serves its document at the standard path
//! alone, and takes no agent older than the first release that reads that path: the
//! construct's default `lowestAgentVersion` there (`OUTSIDE_ISSUER_AGENT_VERSION` in
//! `packages/zae-tunnel-cdk/src/broker.ts`). One at the construct's own pool serves release
//! 0.1.0's document beside it, and takes the agent of 0.1.0 on.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use serde_json::json;
use tempfile::TempDir;
use tokio::{sync::oneshot, task::JoinHandle, time::sleep};
use zae_tunnel_agent_0_1::{Event, Registration, Remote, Settings, Tunnels, register, run};
use zae_tunnel_types_0_1::{RegistrationCode, Service};

use crate::replay::{self, Aws};

const TUNNEL: &str = "5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11";

/// The broker's own address, which the device registers through, and another of its.
const OWN: [&str; 2] = ["https://broker.example", "https://tunnel.example"];

/// What the agent of 0.1.1 says at a broker whose lowest version is 0.2.0.
const UPDATE: &str =
    "a newer zae-tunnel is needed: this one is 0.1.1, and its broker accepts 0.2.0 or newer";

/// A device with the agent of release 0.1.1, its tunnel registered with a code that names
/// both of the broker's addresses.
struct Device {
    tunnels: Tunnels,
    registration: Registration,
    remote: Remote,
    told: Arc<Mutex<Vec<String>>>,
    _home: TempDir,
}

impl Device {
    async fn register(aws: &Aws) -> Device {
        let home = tempfile::tempdir().unwrap();
        let tunnels = Tunnels::new(home.path().join("tunnels"));
        let mut code = serde_json::to_value(replay::code(TUNNEL, "desk")).unwrap();
        code["addresses"] = json!(OWN);
        let code: RegistrationCode = serde_json::from_value(code).unwrap();
        let remote = Remote::aws().unwrap().at(&aws.url).unwrap();
        let registration = register(&code, &tunnels, &remote).await.unwrap();
        Device {
            tunnels,
            registration,
            remote,
            told: Arc::default(),
            _home: home,
        }
    }

    /// The addresses under which the device knows its tunnel, as its program reads them.
    fn addresses(&self) -> Vec<String> {
        self.tunnels.addresses(&self.registration.tunnel)
    }

    /// Runs the agent until what it gives back is dropped.
    fn run(&self) -> (oneshot::Sender<()>, JoinHandle<()>) {
        let (tunnels, remote) = (self.tunnels.clone(), self.remote.clone());
        let told = self.told.clone();
        let report = Arc::new(move |_: &str, event: &Event| {
            told.lock().unwrap().push(event.to_string());
        });
        let (stop, stopped) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            let stopped = async {
                let _ = stopped.await;
            };
            run(&tunnels, &remote, &Settings::default(), report, stopped).await;
        });
        (stop, task)
    }

    fn told(&self, what: &str) -> usize {
        self.told
            .lock()
            .unwrap()
            .iter()
            .filter(|it| *it == what)
            .count()
    }

    async fn until_told(&self, what: &str) {
        for _ in 0..400 {
            if self.told(what) > 0 {
                return;
            }
            sleep(Duration::from_millis(50)).await;
        }
        panic!("never told {what}: {:?}", self.told.lock().unwrap());
    }
}

#[tokio::test]
async fn a_released_agent_at_a_broker_of_an_outside_issuer_says_once_that_a_newer_one_is_needed_and_runs_on()
 {
    let aws = Aws::replay(&["register", "session", "report"]).await;
    aws.resource_document_at(OWN[1], &OWN);
    aws.broker_addresses(&OWN);
    aws.accept_from("0.2.0");

    let device = Device::register(&aws).await;
    let (stop, task) = device.run();

    device.until_told("online").await;
    device.until_told(UPDATE).await;
    // What it asked of AWS and the broker so far was as recorded. What a session's channel
    // carries is not compared after this, as in the agent crate's own tests of a session.
    aws.assert_as_recorded();
    // It runs on: a session that the broker starts for the tunnel, as it does for a client
    // that asks at the address the device registered through, is served.
    aws.start_session("a@example.com-1", "Port");
    let opened = |state: &replay::Inner| state.asked("GET data-channel").len() == 2;
    aws.until("the session's channel is open", opened).await;
    // A change of the tunnel's services is reported, and the broker answers it as before.
    let service = Service::new("web".parse().unwrap(), "8080".parse().unwrap());
    let services = device.tunnels.services(&device.registration.tunnel);
    services.change(|all| all.add(service)).unwrap();
    let reports = |state: &replay::Inner| state.asked("POST report").len() >= 2;
    aws.until("it reports again", reports).await;
    let read = |state: &replay::Inner| !state.asked("GET zae-tunnel at tunnel.example").is_empty();
    aws.until("it reads the other address", read).await;
    sleep(Duration::from_millis(200)).await;
    stop.send(()).unwrap();
    task.await.unwrap();

    assert_eq!(device.told(UPDATE), 1);
    // The tunnel is known on the device under the address it registered through, and not
    // under the broker's other: that address serves nothing at the old path.
    assert_eq!(device.addresses(), [OWN[0]]);
    let state = aws.state();
    assert!(
        state
            .asked("GET oauth-protected-resource at tunnel.example")
            .is_empty()
    );
}

#[tokio::test]
async fn at_the_constructs_own_pool_a_released_agent_confirms_addresses_as_today() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    aws.resource_document_at(OWN[1], &OWN);
    aws.document_at(OWN[1], &OWN);
    aws.broker_addresses(&OWN);

    let device = Device::register(&aws).await;

    assert_eq!(device.addresses(), OWN);
    let (stop, task) = device.run();
    device.until_told("online").await;
    let reported = |state: &replay::Inner| !state.asked("POST report").is_empty();
    aws.until("it reports", reported).await;
    // The broker's answer names both addresses, which the agent reads again.
    let again = |state: &replay::Inner| state.asked("GET zae-tunnel at tunnel.example").len() == 2;
    aws.until("it reads the other address again", again).await;
    sleep(Duration::from_millis(200)).await;
    stop.send(()).unwrap();
    task.await.unwrap();
    assert_eq!(device.addresses(), OWN);
    assert_eq!(device.told(UPDATE), 0);
    aws.assert_as_recorded();
}
