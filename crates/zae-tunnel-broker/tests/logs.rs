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

use emulator::Deployment;
use faults::{Fault, SECRET};
use serde_json::Value;
use tracing_subscriber::util::SubscriberInitExt;

const LIFE: Duration = Duration::from_secs(600);
const ALICE: &str = "11111111-2222-3333-4444-555555555555";

/// Whatever level the Lambda's owner sets for its logs.
#[tokio::test]
async fn no_registration_code_is_logged() {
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
    drop(subscriber);

    let logged = String::from_utf8(logged.0.lock().unwrap().clone()).unwrap();
    // It is for the owner to read what AWS said.
    assert!(logged.contains(SECRET), "{logged}");
    // Also of the sweep, which its caller is told nothing of.
    assert!(logged.contains("DescribeActivations: "), "{logged}");
    for secret in [&code.activation_code, &code.secret()] {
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
