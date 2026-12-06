//! A stand-in for a deployment and a device, for the tests of a client in another language:
//! the broker that the joined tests call, the agent at the other end of each session, and
//! the test app behind it. There is no AWS. Its tunnel is `home`, with the services
//! `echo` and `http` to the test app's services of those names.
//!
//!   cargo run -p zae-tunnel --example stand_in
//!
//! It prints one line of JSON, `{"broker": <its URL>, "token": <an access token it
//! takes>, "nobody": <one it refuses>}`, and then takes one command a line on its
//! standard input, and answers each with one line:
//!
//! - `counts`: what it was asked for, as JSON: `{"sessions": 1, "checked": 0, ...}`;
//! - `drop`: the connections of each session are lost, and it goes on;
//! - `end`: each session ends, as one does that somebody ends in the account;
//! - `refuse <path> <status> <JSON>`: the next call of the path, one of `/sessions`,
//!   `/check`, `/grants` and `/resume`, is answered so.
//!
//! An answer is `ok`, or the counts, or `error: <why>`. It exits when its standard input
//! ends.

#[allow(dead_code)]
#[path = "../tests/joined/ends.rs"]
mod ends;

use ends::{Ends, token};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader, stdin};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.add_app_service("http").await;
    let started = json!({
        "broker": ends.client.broker(),
        "token": "the-access-token",
        "nobody": token("owner-1", "nobody"),
    });
    println!("{started}");

    let mut lines = BufReader::new(stdin()).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let answer = match command(&ends, &line) {
            Ok(answer) => answer,
            Err(why) => format!("error: {why}"),
        };
        println!("{answer}");
    }
}

fn command(ends: &Ends, line: &str) -> Result<String, String> {
    let mut words = line.trim().splitn(4, ' ');
    match (words.next(), words.next(), words.next(), words.next()) {
        (Some("counts"), None, ..) => {
            let state = ends.state();
            let counts = json!({
                "sessions": state.asked.len(),
                "checked": state.checked.len(),
                "grants": state.further.len(),
                "resumed": state.resumed.len(),
                "terminated": state.terminated.len(),
            });
            Ok(counts.to_string())
        }
        (Some("drop"), None, ..) => {
            ends.drop_connections();
            Ok("ok".into())
        }
        (Some("end"), None, ..) => {
            ends.end_sessions();
            Ok("ok".into())
        }
        (Some("refuse"), Some(path), Some(status), Some(answer)) => {
            let path = match path {
                "/sessions" => "/sessions",
                "/check" => "/check",
                "/grants" => "/grants",
                "/resume" => "/resume",
                _ => return Err(format!("no such path: {path}")),
            };
            let status = status.parse().map_err(|_| "no status".to_owned())?;
            let answer: Value = serde_json::from_str(answer).map_err(|e| e.to_string())?;
            ends.state().refusals.insert(path, (status, answer));
            Ok("ok".into())
        }
        _ => Err(format!("no such command: {line}")),
    }
}
