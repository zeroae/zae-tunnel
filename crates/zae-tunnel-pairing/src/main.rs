//! Our session layer as a client in a plain session, as AWS's own client is one: the
//! pairing of our client with AWS's agent (`scripts/pairings/run.mjs`). A test program,
//! never shipped.
//!
//! ```text
//! zae-tunnel-pairing < start.json
//! ```
//!
//! Its input is what AWS answers a call to `StartSession`, as JSON with at least
//! `SessionId`, `TokenValue` and `StreamUrl`: what AWS's command line hands its own
//! client. It holds no credential. It listens on `127.0.0.1`, at a port the system picks,
//! prints that address on a line, and carries each connection to it over the session, as
//! AWS's client does for a port forwarding session. It reports the version of AWS's
//! client that `upstream/aws-client/version.txt` pins.
//!
//! It runs until it is stopped, and exits with 1 when the session ends before that: a
//! session that was lost is not resumed, which needs credentials.

use std::{io::Read, net::Ipv4Addr, process::ExitCode};

use http::Request;
use serde::Deserialize;
use tokio::{net::TcpListener, task::JoinSet};
use zae_tunnel_core::session::{Settings, plain::Input};
use zae_tunnel_native::{
    Http, WebSocket, ask_for_websocket,
    plain::{Driver, Happened, carry},
};

/// What `upstream/aws-client/version.txt` pins.
const VERSION: &str = include_str!("../../../upstream/aws-client/version.txt").trim_ascii();

/// What AWS answers a session's start. A reader ignores a member it does not know.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Started {
    session_id: String,
    token_value: String,
    stream_url: String,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match run().await {
        Ok(never) => match never {},
        Err(why) => {
            eprintln!("zae-tunnel-pairing: {why}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<std::convert::Infallible, String> {
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .map_err(|error| format!("its input cannot be read: {error}"))?;
    let started: Started = serde_json::from_str(&input)
        .map_err(|_| "its input is not what AWS answers a session's start".to_owned())?;
    let mut socket = open(&started.stream_url).await?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|error| format!("it cannot listen: {error}"))?;
    let address = listener.local_addr().map_err(|error| error.to_string())?;

    let mut driver = Driver::client(VERSION.into(), Settings::default());
    driver.handle(Input::Connected {
        token: &started.token_value,
    });
    println!("{address}");
    eprintln!("session {}", started.session_id);

    // Connections that came before the session was open.
    let mut waiting = Some(Vec::new());
    let mut carried = JoinSet::new();
    let ended = loop {
        tokio::select! {
            happened = driver.next(Some(&mut socket)) => match happened {
                Happened::Open => {
                    for connection in waiting.take().into_iter().flatten() {
                        if let Some(stream) = driver.open() {
                            carried.spawn(async move { carry(&stream, connection).await });
                        }
                    }
                }
                // A client is given none.
                Happened::Opened(_) => {}
                Happened::Reconnect => driver.handle(Input::Lost),
                Happened::Ended(error) => break error,
            },
            accepted = listener.accept() => {
                let Ok((connection, _)) = accepted else { continue };
                match &mut waiting {
                    Some(waiting) => waiting.push(connection),
                    None => match driver.open() {
                        Some(stream) => {
                            carried.spawn(async move { carry(&stream, connection).await });
                        }
                        // No more may be open: the connection is closed.
                        None => drop(connection),
                    },
                }
            }
            Some(_) = carried.join_next() => {}
        }
    };
    Err(format!("the session ended: {ended:?}"))
}

/// Opens the WebSocket at a session's stream address, with TLS.
async fn open(stream_url: &str) -> Result<WebSocket, String> {
    let not = || "its input holds no address of a session's stream".to_owned();
    let url = match stream_url.split_once("://") {
        Some(("wss", rest)) => format!("https://{rest}"),
        _ => return Err(not()),
    };
    let mut request = Request::get(url).body(Vec::new()).map_err(|_| not())?;
    ask_for_websocket(&mut request);
    let http = Http::new(&format!("zae-tunnel-pairing/{VERSION}")).map_err(|error| error.0)?;
    let (answer, socket) = http.websocket(request).await.map_err(|error| error.0)?;
    socket.ok_or_else(|| format!("the session's stream answered {}", answer.status()))
}
