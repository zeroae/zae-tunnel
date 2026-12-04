//! What stands between a client and its broker on this machine, and keeps a copy of what
//! the client's WebSocket carries.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use axum::{
    Router,
    body::Body,
    extract::{
        Request, State,
        ws::{Message, WebSocketUpgrade},
    },
    response::{IntoResponse, Response},
    routing::get,
};
use http::{HeaderMap, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use zae_tunnel_client::Error;
use zae_tunnel_native::{Frame, Http, Incoming, WebSocket, ask_for_websocket};

/// A broker's stand-in, which only passes on.
pub struct Relay(Arc<Shared>);

struct Shared {
    /// Its own address, and the broker's.
    url: String,
    broker: String,
    http: Http,
    seen: Mutex<Seen>,
}

#[derive(Default)]
struct Seen {
    /// How many sessions the client asked for.
    sessions: usize,
    /// And further grants.
    further_grants: usize,
    /// Where the last one's stream is, and its token.
    stream_url: String,
    token: String,
    /// Each message that the client's WebSocket carried.
    crossed: Vec<Vec<u8>>,
}

impl Relay {
    pub async fn start(broker: &str) -> Result<Relay, Error> {
        let failed = |error: String| Error::BrokerUnreachable(error);
        let listener = TcpListener::bind("127.0.0.1:0").await;
        let listener = listener.map_err(|error| failed(error.to_string()))?;
        let address = listener.local_addr();
        let address = address.map_err(|error| failed(error.to_string()))?;
        let shared = Arc::new(Shared {
            url: format!("http://{address}"),
            broker: broker.trim_end_matches('/').to_owned(),
            http: Http::new("zae-tunnel-rust-example").map_err(|it| failed(it.to_string()))?,
            seen: Mutex::default(),
        });
        let app = Router::new()
            .route("/stream", get(stream))
            .fallback(call)
            .with_state(shared.clone());
        tokio::spawn(async move { axum::serve(listener, app).await });
        Ok(Relay(shared))
    }

    pub fn url(&self) -> &str {
        &self.0.url
    }

    pub fn sessions(&self) -> usize {
        self.0.seen().sessions
    }

    pub fn further_grants(&self) -> usize {
        self.0.seen().further_grants
    }

    pub fn token(&self) -> String {
        self.0.seen().token.clone()
    }

    pub fn crossed(&self) -> Vec<Vec<u8>> {
        self.0.seen().crossed.clone()
    }
}

impl Shared {
    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Passes a call on to the broker. The stream of a session that it starts is at the
/// relay.
async fn call(State(shared): State<Arc<Shared>>, request: Request) -> Response {
    let (asked, body) = request.into_parts();
    let path = asked.uri.path().to_owned();
    let Ok(body) = body.collect().await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let url = format!("{}{path}", shared.broker);
    let mut passed = http::Request::builder().method(asked.method).uri(url);
    for name in [header::AUTHORIZATION, header::CONTENT_TYPE] {
        if let Some(value) = asked.headers.get(&name) {
            passed = passed.header(name, value);
        }
    }
    let Ok(passed) = passed.body(body.to_bytes().to_vec()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    match path.as_str() {
        "/sessions" => shared.seen().sessions += 1,
        "/grants" => shared.seen().further_grants += 1,
        _ => {}
    }
    let answer = match shared.http.exchange(passed).await {
        Ok(answer) => answer,
        Err(error) => return (StatusCode::BAD_GATEWAY, error.to_string()).into_response(),
    };
    let (status, body) = (answer.status(), answer.into_body());
    let mut started: Value = serde_json::from_slice(&body).unwrap_or_default();
    if started["stream_url"].is_string() {
        let mut seen = shared.seen();
        seen.token = started["token"].as_str().unwrap_or_default().to_owned();
        seen.stream_url = started["stream_url"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let relay = shared.url.replacen("http://", "ws://", 1);
        started["stream_url"] = json!(format!("{relay}/stream"));
        return (status, started.to_string()).into_response();
    }
    (status, Body::from(body)).into_response()
}

/// Opens a session's stream, and carries what the client's WebSocket does.
async fn stream(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    // The client's key is of its own WebSocket, and nothing else of it is for the other.
    drop(headers);
    let url = shared.seen().stream_url.replacen("ws", "http", 1);
    let opened = async {
        let mut request = http::Request::get(url).body(Vec::new()).ok()?;
        ask_for_websocket(&mut request);
        shared.http.websocket(request).await.ok()?.1
    };
    match opened.await {
        Some(far) => upgrade.on_upgrade(|near| carry(shared, near, far)),
        None => StatusCode::BAD_GATEWAY.into_response(),
    }
}

async fn carry(shared: Arc<Shared>, mut near: axum::extract::ws::WebSocket, mut far: WebSocket) {
    let keep = |bytes: &[u8]| shared.seen().crossed.push(bytes.to_vec());
    loop {
        tokio::select! {
            message = near.recv() => {
                let frame = match message {
                    Some(Ok(Message::Text(text))) => Frame::Text(text.to_string()),
                    Some(Ok(Message::Binary(bytes))) => Frame::Binary(bytes),
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                };
                keep(match &frame {
                    Frame::Text(text) => text.as_bytes(),
                    Frame::Binary(bytes) => bytes,
                });
                if far.send(frame).await.is_err() {
                    break;
                }
            }
            incoming = far.next() => match incoming {
                Incoming::Message(bytes) => {
                    keep(&bytes);
                    if near.send(Message::Binary(bytes)).await.is_err() {
                        break;
                    }
                }
                Incoming::Alive => {}
                Incoming::Closed => break,
            }
        }
    }
    far.close().await;
}
