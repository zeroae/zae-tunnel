//! What stands between a client and its broker on this machine, and keeps a copy of what
//! the client's WebSocket carries. It can stand for a network that carries nothing, and
//! for a broker that gives no further grant.

use std::sync::{
    Arc, Mutex, MutexGuard, PoisonError,
    atomic::{AtomicBool, Ordering},
};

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
use tokio::{net::TcpListener, sync::watch};
use zae_tunnel_client::Error;
use zae_tunnel_native::{Frame, Http, Incoming, WebSocket, ask_for_websocket};

/// A broker's stand-in, which only passes on.
pub struct Tap(Arc<Shared>);

struct Shared {
    /// Its own address, and the broker's.
    url: String,
    broker: String,
    http: Http,
    seen: Mutex<Seen>,
    /// Whether the network carries nothing.
    held: watch::Sender<bool>,
    /// Whether the client's asks for a further grant are refused.
    withholding: AtomicBool,
}

#[derive(Default)]
struct Seen {
    /// How many sessions the client asked for.
    sessions: usize,
    /// And further grants, and resumes.
    further_grants: usize,
    resumes: usize,
    /// How many asks for a further grant were refused.
    withheld: usize,
    /// Where the last one's stream is, and its token.
    stream_url: String,
    token: String,
    /// Each message that the client's WebSocket carried.
    crossed: Vec<Vec<u8>>,
}

impl Tap {
    pub async fn start(broker: &str) -> Result<Tap, Error> {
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
            held: watch::channel(false).0,
            withholding: AtomicBool::new(false),
        });
        let app = Router::new()
            .route("/stream", get(stream))
            .fallback(call)
            .with_state(shared.clone());
        tokio::spawn(async move { axum::serve(listener, app).await });
        Ok(Tap(shared))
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

    pub fn resumes(&self) -> usize {
        self.0.seen().resumes
    }

    /// Refuses the client's asks for a further grant from now on, as a broker would that
    /// cannot be reached, or passes them on again. A grant that is not renewed runs out.
    pub fn withhold_grants(&self, withheld: bool) {
        self.0.withholding.store(withheld, Ordering::Relaxed);
    }

    pub fn grants_withheld(&self) -> usize {
        self.0.seen().withheld
    }

    /// Has nothing cross from now on, or everything again. The connections that there
    /// were are lost then, as a network drops them that changed.
    pub fn hold(&self, held: bool) {
        self.0.held.send_replace(held);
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

    /// Returns once the network carries something.
    async fn carries(&self) {
        // Its other end is here.
        let _ = self.held.subscribe().wait_for(|held| !held).await;
    }

    /// Returns once the network carries nothing.
    async fn holds(&self) {
        let _ = self.held.subscribe().wait_for(|held| *held).await;
    }
}

/// Passes a call on to the broker. The stream of a session that it starts is at the
/// tap.
async fn call(State(shared): State<Arc<Shared>>, request: Request) -> Response {
    shared.carries().await;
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
    if path == "/grants" && shared.withholding.load(Ordering::Relaxed) {
        shared.seen().withheld += 1;
        let refused = json!({"error": "unavailable", "message": "the tap withholds grants"});
        return (StatusCode::SERVICE_UNAVAILABLE, refused.to_string()).into_response();
    }
    match path.as_str() {
        "/sessions" => shared.seen().sessions += 1,
        "/grants" => shared.seen().further_grants += 1,
        "/resume" => shared.seen().resumes += 1,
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
        let tap = shared.url.replacen("http://", "ws://", 1);
        started["stream_url"] = json!(format!("{tap}/stream"));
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
    shared.carries().await;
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
            () = shared.holds() => {
                shared.carries().await;
                break;
            }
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

#[cfg(test)]
mod tests {
    use axum::routing::post;

    use super::*;

    /// A broker that gives a further grant to whoever asks.
    async fn granting() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = Router::new().route("/grants", post(|| async { r#"{"grant":"g"}"# }));
        tokio::spawn(async move { axum::serve(listener, app).await });
        format!("http://{address}")
    }

    async fn ask(tap: &Tap) -> StatusCode {
        let client = Http::new("test").unwrap();
        let request = http::Request::post(format!("{}/grants", tap.url()))
            .body(b"{}".to_vec())
            .unwrap();
        client.exchange(request).await.unwrap().status()
    }

    #[tokio::test]
    async fn a_tap_that_withholds_grants_refuses_each_ask_and_counts_it() {
        let tap = Tap::start(&granting().await).await.unwrap();

        let passed = ask(&tap).await;
        tap.withhold_grants(true);
        let withheld = [ask(&tap).await, ask(&tap).await];
        tap.withhold_grants(false);
        let again = ask(&tap).await;

        assert_eq!(passed, StatusCode::OK);
        assert_eq!(withheld, [StatusCode::SERVICE_UNAVAILABLE; 2]);
        assert_eq!(again, StatusCode::OK);
        assert_eq!((tap.grants_withheld(), tap.further_grants()), (2, 2));
    }
}
