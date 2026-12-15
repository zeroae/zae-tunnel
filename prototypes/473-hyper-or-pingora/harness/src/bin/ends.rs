//! PROTOTYPE (#473). The stand-in's broker, the device's agent and the test app, as
//! `crates/zae-tunnel/examples/stand_in.rs` makes them, with two more services of our own
//! that lead to ports given on the command line. It reuses the joined tests' `ends.rs` as
//! it is. Prints one JSON line; exits when stdin ends.
//!
//!   ends --probe-port N --t3-port N --rec-port N
#[allow(dead_code)]
#[path = "../../../../../crates/zae-tunnel/tests/joined/ends.rs"]
mod ends;

use ends::Ends;
use serde_json::json;
use tokio::io::{AsyncBufReadExt, BufReader, stdin};

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |name: &str| {
        let at = args.iter().position(|a| a == name)?;
        args.get(at + 1).cloned()
    };
    let ends = Ends::start().await;
    ends.add_app_service("http").await; // the test app: /source/N, /sink, /websocket
    ends.add_app_service("echo").await;
    if let Some(port) = arg("--probe-port") {
        ends.add_service("probe", &format!("127.0.0.1:{port}"));
    }
    if let Some(port) = arg("--rec-port") {
        ends.add_service("rec", &format!("127.0.0.1:{port}"));
    }
    if let Some(port) = arg("--t3-port") {
        ends.add_service("t3", &format!("127.0.0.1:{port}"));
    }
    println!(
        "{}",
        json!({"broker": ends.client.broker(), "token": "the-access-token", "app": ends.app.http.to_string()})
    );
    let mut lines = BufReader::new(stdin()).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        match line.trim() {
            "drop" => ends.drop_connections(),
            "end" => ends.end_sessions(),
            _ => {}
        }
        println!("ok");
    }
}
