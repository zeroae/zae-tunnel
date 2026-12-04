//! What the broker logs. Alone in its program, because a subscriber that comes and
//! goes beside other tests misses some of it.
#![cfg(target_os = "linux")]
// The other tests' helpers, each of which uses a part of them.
#![allow(dead_code)]

mod emulator;
mod faults;
mod gateway;

use std::{
    io,
    sync::{Arc, Mutex},
    time::Duration,
};

use emulator::{Deployment, NOISE, TUNNEL_X, jwk};
use faults::{Fault, SECRET};
use serde_json::{Value, json};
use tracing_subscriber::util::SubscriberInitExt;

const LIFE: Duration = Duration::from_secs(600);
const ALICE: &str = "11111111-2222-3333-4444-555555555555";

/// Whatever level the Lambda's owner sets for its logs.
#[tokio::test]
async fn no_registration_code_no_signature_and_nothing_that_opens_a_session_is_logged() {
    let logged = Logged::default();
    let writer = logged.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing_subscriber::filter::LevelFilter::TRACE)
        .with_writer(move || writer.clone())
        .set_default();
    let deployment = Deployment::new().await;

    deployment.faults.set("DescribeActivations", Fault::Refused);
    let code = deployment.code(ALICE, "home").await;
    deployment.faults.set("Query", Fault::Refused);
    deployment
        .call(ALICE, "GET", "/tunnels", &Value::Null)
        .await;
    deployment.faults.clear();

    let node = deployment.node().await;
    deployment.reported(ALICE, "desk", &node).await;
    let request = json!({
        "tunnel": "desk",
        "mapping": "web",
        "client_key": jwk(TUNNEL_X),
        "protocols": [NOISE],
    });
    let started = deployment.call(ALICE, "POST", "/sessions", &request).await;
    assert_eq!(started.status, 201, "{started:?}");
    let known = json!({"session": started.body["session"]});
    let resumed = deployment.call(ALICE, "POST", "/resume", &known).await;
    assert_eq!(resumed.status, 200, "{resumed:?}");
    deployment.faults.set("ResumeSession", Fault::Denied);
    let denied = deployment.call(ALICE, "POST", "/resume", &known).await;
    assert_eq!(denied.status, 503, "{denied:?}");
    deployment.faults.set("UpdateItem SET", Fault::Refused);
    deployment.faults.set("TerminateSession", Fault::Refused);
    let refused = deployment.call(ALICE, "POST", "/sessions", &request).await;
    assert_eq!(refused.status, 503, "{refused:?}");
    deployment.faults.clear();

    let report = json!({
        "tunnel": code.tunnel,
        "public_key": jwk(TUNNEL_X),
        "protocols": [NOISE],
        "mappings": [],
        "sent": 1,
    });
    let node = "mi-0123456789abcdef0";
    deployment.faults.list_node(node, Some(&code.activation_id));
    for (fault, status) in [(None, 200), (Some("UpdateItem SET"), 503)] {
        if let Some(call) = fault {
            deployment.faults.set(call, Fault::Refused);
        }
        let answer = deployment.report(node, &report).await;
        assert_eq!(answer.status, status, "{answer:?}");
    }
    drop(subscriber);

    let logged = String::from_utf8(logged.0.lock().unwrap().clone()).unwrap();
    // It is for the owner to read what AWS said.
    assert!(logged.contains(SECRET), "{logged}");
    // Also of the sweep, which its caller is told nothing of.
    assert!(logged.contains("DescribeActivations: "), "{logged}");
    // And of a session that may be left.
    assert!(logged.contains("TerminateSession: "), "{logged}");
    let opens = |member: &str| started.body[member].as_str().unwrap().to_owned();
    let opens = ["token", "grant", "stream_url"].map(opens);
    let opens_again = |member: &str| resumed.body[member].as_str().unwrap().to_owned();
    let opens_again = ["token", "stream_url"].map(opens_again);
    let codes = [code.activation_code.clone(), code.secret()];
    // What a node's call is signed with, which API Gateway passes on.
    let signed = ["a-credential", "a-session-token"].map(str::to_owned);
    for secret in codes
        .iter()
        .chain(&opens)
        .chain(&opens_again)
        .chain(&signed)
    {
        assert!(!logged.contains(secret), "{secret} is logged");
    }
}

/// What is logged.
#[derive(Clone, Default)]
struct Logged(Arc<Mutex<Vec<u8>>>);

impl io::Write for Logged {
    fn write(&mut self, text: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(text)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
