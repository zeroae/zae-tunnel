//! AWS's services and the broker, replayed on loopback from the recordings in
//! `tests/recordings`. What is asked of it is compared with what was recorded, and its
//! signature is checked as AWS checks it. In place of each secret that a recording
//! leaves out, it gives one it made.

// Each file of tests uses some of this.
#![allow(dead_code)]

use std::{
    collections::{HashMap, HashSet},
    fs, mem,
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Router,
    body::Body,
    extract::{
        FromRequestParts, Request, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode, request::Parts},
    response::{IntoResponse, Response},
};
use base64::{Engine, prelude::BASE64_STANDARD};
use http_body_util::BodyExt;
use ring::hmac;
use rsa::{
    PublicKey,
    pkcs8::DecodePublicKey,
    pss::{Signature, VerifyingKey},
    signature::Verifier,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::{net::TcpListener, sync::broadcast, time::sleep};
use zae_tunnel_agent::{Remote, recording};
use zae_tunnel_core::session::Frame;
use zae_tunnel_types::RegistrationCode;

/// A registration code for a tunnel.
pub fn code(tunnel: &str, name: &str) -> RegistrationCode {
    code_at("https://broker.example", tunnel, name)
}

/// A registration code for a tunnel of another broker.
pub fn code_at(broker: &str, tunnel: &str, name: &str) -> RegistrationCode {
    let code = json!({
        "broker": broker,
        "region": "us-east-1",
        "tunnel": tunnel,
        "name": name,
        "activation_id": "9bb6b5c9-afcd-4bad-8683-51f7e536cc72",
        "activation_code": "the activation code",
    });
    serde_json::from_value(code).unwrap()
}

/// Where a test joins a client's end to a session's channel, by the session's id after it.
/// The stand-in joins the two ends directly, as `Ends` in `crates/zae-tunnel/tests/joined`
/// does, with nothing that acts as AWS's session service, and only where a test asks it to.
pub const JOINED: &str = "/joined/";

/// What the stand-in is, by the recordings it replays.
pub struct Aws {
    pub url: String,
    shared: Arc<Shared>,
}

struct Shared {
    recorded: Vec<Recorded>,
    state: Mutex<Inner>,
    /// What is done to each WebSocket that is open.
    open: broadcast::Sender<Act>,
    /// The calls that were not answered are, when it says so.
    answer: broadcast::Sender<()>,
    /// The client's end of each session that a test joined, by the session's id, until the
    /// agent's channel of the session takes it.
    joined: Mutex<HashMap<String, WebSocket>>,
}

/// A request of a recording, and what came of it.
struct Recorded {
    request: Value,
    answer: Value,
    /// What crossed the WebSocket it opened.
    frames: Vec<Value>,
}

#[derive(Clone, Debug)]
enum Act {
    /// They are gone, with no word.
    Drop,
    /// The control channels are there, and nobody is at their other end.
    Hang,
    /// A message on each control channel.
    Say(&'static str, Value),
    /// A client's end of the session of this id is there to join.
    Join(String),
}

#[derive(Default)]
pub struct Inner {
    /// What was asked, in order.
    pub asked: Vec<Asked>,
    /// What was not as recorded, or not signed as it should be.
    pub problems: Vec<String>,
    /// The control channels that are open, by the node's id.
    pub online: HashSet<String>,
    /// The control channels that the agent closed, with a word.
    pub goodbyes: usize,
    /// What was sent over each data channel, by the session's id.
    pub sessions: HashMap<String, Vec<String>>,
    /// How many sessions the agent said are not served, over control channels.
    pub failed: usize,
    /// Every secret that it was told, or that it made.
    pub secrets: Vec<String>,
    /// The calls that are refused, each with a status and a body.
    refuse: Vec<(String, u16, Value)>,
    /// The calls that are not answered in this time.
    silent: HashSet<String>,
    /// How long credentials hold, if not for an hour.
    lifetime: Option<u64>,
    /// How many of the answers that give credentials ask for another key of the node.
    rotate: usize,
    /// The public keys that each node had before the one it has.
    retired: HashMap<String, Vec<String>>,
    /// Public keys that a node signs with and that were never its own.
    strangers: Vec<String>,
    /// What a request signed with a key that the node does not have gets, if not what
    /// AWS answers.
    unheld: Option<(u16, Value)>,
    /// The lowest version of the agent, if not its own.
    lowest: Option<String>,
    /// The broker's addresses, which a broker of this release answers a report with, and
    /// the recordings are from before.
    addresses: Option<Vec<String>>,
    /// What the tunnel's owner asked of its services that the agent has not answered, which
    /// a broker of this release hands it in each answer to a report, as the recordings are
    /// from before.
    asks: Vec<Value>,
    /// The agent's answers to them, as it reported them, in order.
    pub answers: Vec<Value>,
    /// The metadata document served at each address of a broker at release 0.1.0's path,
    /// by the address's host: the addresses it lists, or none where it never answers. At a
    /// host not here, there is none, and the stand-in answers 404.
    documents: HashMap<String, Option<Vec<String>>>,
    /// The same of the document at the standard path, RFC 9728's, which lists them in
    /// `zae_tunnel` (spec #360, decision 3).
    resources: HashMap<String, Option<Vec<String>>>,
    /// The keys that the broker signs grants with, as it shows them, if it shows any: under
    /// every address, as they are the broker's. Where it shows none, the stand-in answers
    /// 404.
    keys: Option<Value>,
    replayed: HashSet<usize>,
    /// The public key and the fingerprint of each node.
    nodes: HashMap<String, (String, String)>,
    /// The node, the secret key and the session token of each access key.
    roles: HashMap<String, (String, String, String)>,
    /// The channel that each token is for.
    tokens: HashMap<String, String>,
    made: usize,
}

#[derive(Clone, Debug)]
pub struct Asked {
    /// The operation, or the method and the path.
    pub what: String,
    /// The node that asked.
    pub node: String,
    pub headers: HeaderMap,
    pub body: Value,
}

/// What the placeholders of a recording stand for.
type Names = HashMap<&'static str, Value>;

impl Aws {
    pub async fn replay(recordings: &[&str]) -> Aws {
        let shared = Arc::new(Shared {
            recorded: recordings.iter().flat_map(|name| read(name)).collect(),
            state: Mutex::default(),
            open: broadcast::channel(1000).0,
            answer: broadcast::channel(1).0,
            joined: Mutex::default(),
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let app = Router::new().fallback(serve).with_state(shared.clone());
        tokio::spawn(async move { axum::serve(listener, app).await });
        Aws { url, shared }
    }

    pub fn remote(&self) -> Remote {
        Remote::aws().unwrap().at(&self.url).unwrap()
    }

    pub fn state(&self) -> MutexGuard<'_, Inner> {
        self.shared.state.lock().unwrap()
    }

    /// Nothing was asked but what was recorded.
    pub fn assert_as_recorded(&self) {
        assert_eq!(self.state().problems, Vec::<String>::new());
    }

    /// Answers the calls of `what` like this from now on.
    pub fn refuse(&self, what: &str, status: u16, body: Value) {
        let refusal = (what.to_owned(), status, body);
        self.state().refuse.push(refusal);
    }

    /// Does not answer them.
    pub fn ignore(&self, what: &str) {
        self.state().silent.insert(what.to_owned());
    }

    /// Answers those that it did not.
    pub fn answer(&self) {
        let _ = self.shared.answer.send(());
    }

    /// Answers all as recorded again.
    pub fn recover(&self) {
        let mut state = self.state();
        state.refuse.clear();
        state.silent.clear();
    }

    pub fn credentials_hold(&self, seconds: u64) {
        self.state().lifetime = Some(seconds);
    }

    /// Asks for another key of the node in the next answer that gives credentials.
    pub fn ask_for_another_key(&self) {
        self.state().rotate += 1;
    }

    /// Takes a request that is signed with this key, which no node had, for one that a
    /// node signed with a key that AWS does not take.
    pub fn never_took(&self, public: &str) {
        self.state().strangers.push(public.to_owned());
    }

    /// Answers a request signed with a key that the node does not have like this, as AWS
    /// might when it cannot check the key this time.
    pub fn answer_unheld_keys(&self, status: u16, body: Value) {
        self.state().unheld = Some((status, body));
    }

    /// Accepts no agent of a lower version.
    pub fn accept_from(&self, version: &str) {
        self.state().lowest = Some(version.to_owned());
    }

    /// Answers a report with these addresses of the broker.
    pub fn broker_addresses(&self, addresses: &[&str]) {
        self.state().addresses = Some(addresses.iter().map(|it| it.to_string()).collect());
    }

    /// Serves at `address`, as a broker's metadata document, one that lists `addresses`
    /// as the broker's.
    pub fn document_at(&self, address: &str, addresses: &[&str]) {
        let addresses = addresses.iter().map(|it| it.to_string()).collect();
        self.state()
            .documents
            .insert(host(address), Some(addresses));
    }

    /// Serves at `address`, at the standard path, the document that a broker of this
    /// release serves there, listing `addresses` as the broker's. A broker of an issuer
    /// outside the deployment serves it alone; one of the construct's own pool serves
    /// [`Aws::document_at`]'s beside it (spec #360, decision 38).
    pub fn resource_document_at(&self, address: &str, addresses: &[&str]) {
        let addresses = addresses.iter().map(|it| it.to_string()).collect();
        self.state()
            .resources
            .insert(host(address), Some(addresses));
    }

    /// Shows these as the keys that the broker signs grants with.
    pub fn grant_keys(&self, keys: Value) {
        self.state().keys = Some(keys);
    }

    /// Never answers a request for a document at `address`, at either path.
    pub fn silent_document_at(&self, address: &str) {
        let mut state = self.state();
        state.documents.insert(host(address), None);
        state.resources.insert(host(address), None);
    }

    /// Hands the agent this, as the tunnel's owner asked it, in the answer to each report
    /// until the agent answers it.
    pub fn ask(&self, asked: Value) {
        self.state().asks.push(asked);
    }

    /// Breaks every WebSocket.
    pub fn drop_channels(&self) {
        self.shared.open.send(Act::Drop).unwrap();
    }

    /// Leaves every control channel open, and nobody there.
    pub fn hang_channels(&self) {
        self.shared.open.send(Act::Hang).unwrap();
    }

    /// Says something to each node.
    pub fn say(&self, kind: &'static str, payload: Value) {
        self.shared.open.send(Act::Say(kind, payload)).unwrap();
    }

    /// Starts a session to each node.
    pub fn start_session(&self, id: &str, session_type: &str) {
        let properties = json!({"type": "LocalPortForwarding", "portNumber": "1"});
        let content = json!({
            "DocumentContent": {"sessionType": session_type, "properties": properties},
            "SessionId": id,
        });
        let payload = json!({"schemaVersion": 1, "content": content.to_string()});
        self.say("interactive_shell", payload);
    }

    /// Waits until this is so, for as long as any of it can take.
    pub async fn until(&self, what: &str, mut so: impl FnMut(&Inner) -> bool) {
        for _ in 0..400 {
            if so(&self.state()) {
                return;
            }
            sleep(Duration::from_millis(50)).await;
        }
        let state = self.state();
        let asked: Vec<_> = state.asked.iter().map(|it| &it.what).collect();
        panic!(
            "never: {what}; asked {asked:?}, problems {:?}",
            state.problems
        );
    }
}

impl Inner {
    pub fn asked(&self, what: &str) -> Vec<&Asked> {
        self.asked.iter().filter(|it| it.what == what).collect()
    }

    fn make(&mut self, kind: &str) -> String {
        self.made += 1;
        let made = format!("{kind}{:06}made", self.made);
        self.secrets.push(made.clone());
        made
    }
}

fn read(name: &str) -> Vec<Recorded> {
    // From whichever crate's tests these are: one of crates/, or the tests of released
    // crates in tests/released, a workspace of their own.
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let crates = [manifest.join(".."), manifest.join("../../crates")];
    let crates = crates
        .iter()
        .find(|it| it.join("zae-tunnel-agent").is_dir());
    let crates = crates.expect("the crates' folder");
    let folder = crates.join("zae-tunnel-agent/tests/recordings");
    let text = fs::read_to_string(folder.join(format!("{name}.jsonl"))).unwrap();
    let mut recorded: Vec<(u64, Recorded)> = Vec::new();
    for line in text.lines() {
        let mut line: Value = serde_json::from_str(line).unwrap();
        let number = line["exchange"].as_u64().unwrap();
        if line.get("request").is_some() {
            recorded.push((
                number,
                Recorded {
                    request: line["request"].take(),
                    answer: Value::Null,
                    frames: Vec::new(),
                },
            ));
            continue;
        }
        let mut of = recorded.iter_mut();
        let (_, exchange) = of.find(|(of, _)| *of == number).unwrap();
        match line.get("answer") {
            Some(_) => exchange.answer = line["answer"].take(),
            None => exchange.frames.push(line),
        }
    }
    recorded.into_iter().map(|(_, exchange)| exchange).collect()
}

/// The host of an address, as a request to it names it.
fn host(address: &str) -> String {
    let host = address.split_once("://").map_or(address, |(_, host)| host);
    host.trim_end_matches('/').to_owned()
}

/// A broker's document at one of its paths, as the address of the request's host serves
/// it: at the standard path when `standard`, and at release 0.1.0's otherwise. It is the
/// broker's own, so nothing of it is recorded from AWS. Each is as the broker writes it
/// (`crates/zae-tunnel-broker/src/lib.rs`), with only what a device reads of it.
async fn document(shared: &Shared, parts: &Parts, standard: bool) -> Response {
    let host = parts.headers.get("host").and_then(|it| it.to_str().ok());
    let host = host.unwrap_or_default().to_owned();
    let served = {
        let mut state = shared.state.lock().unwrap();
        let path = if standard {
            "oauth-protected-resource"
        } else {
            "zae-tunnel"
        };
        state.asked.push(Asked {
            what: format!("GET {path} at {host}"),
            node: String::new(),
            headers: parts.headers.clone(),
            body: Value::Null,
        });
        let documents = if standard {
            &state.resources
        } else {
            &state.documents
        };
        documents.get(&host).cloned()
    };
    match served {
        Some(Some(addresses)) if standard => {
            let document = json!({
                "resource": format!("https://{host}"),
                "authorization_servers": ["https://issuer.example"],
                "scopes_supported": ["tunnels"],
                "bearer_methods_supported": ["header"],
                "zae_tunnel": {"addresses": addresses},
            });
            let document = document.to_string();
            ([("content-type", "application/json")], document).into_response()
        }
        Some(Some(addresses)) => {
            let document = json!({"addresses": addresses}).to_string();
            ([("content-type", "application/json")], document).into_response()
        }
        Some(None) => std::future::pending().await,
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// The keys that the broker signs grants with. They are the broker's own, so nothing of
/// them is recorded from AWS. An agent asks for them at the stand-in's own address, as it
/// does for a report, and names no host of the broker's.
fn keys(shared: &Shared, parts: &Parts) -> Response {
    let mut state = shared.state.lock().unwrap();
    state.asked.push(Asked {
        what: "GET jwks.json".into(),
        node: String::new(),
        headers: parts.headers.clone(),
        body: Value::Null,
    });
    match &state.keys {
        Some(keys) => ([("content-type", "application/json")], keys.to_string()).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Takes a client's end of a session, for the agent's channel of the session to join.
async fn join(shared: Arc<Shared>, mut parts: Parts) -> Response {
    let session = parts.uri.path()[JOINED.len()..].to_owned();
    let upgrade = WebSocketUpgrade::from_request_parts(&mut parts, &()).await;
    upgrade.unwrap().on_upgrade(move |socket| async move {
        shared
            .joined
            .lock()
            .unwrap()
            .insert(session.clone(), socket);
        let _ = shared.open.send(Act::Join(session));
    })
}

async fn serve(State(shared): State<Arc<Shared>>, request: Request) -> Response {
    let (mut parts, body) = request.into_parts();
    match parts.uri.path() {
        "/.well-known/zae-tunnel" => return document(&shared, &parts, false).await,
        "/.well-known/oauth-protected-resource" => {
            return document(&shared, &parts, true).await;
        }
        "/.well-known/jwks.json" => return keys(&shared, &parts),
        path if path.starts_with(JOINED) => return join(shared, parts).await,
        _ => {}
    }
    let body = body.collect().await.unwrap().to_bytes().to_vec();
    let target = parts.headers.get("x-amz-target");
    let what = match target.and_then(|it| it.to_str().ok()?.split_once('.')) {
        Some((_, operation)) => operation.to_owned(),
        None => {
            let mut path = parts.uri.path().split('/');
            let path = match parts.uri.path() {
                "/report" => "report",
                "/deregister" => "deregister",
                _ => path.nth(2).unwrap_or_default(),
            };
            format!("{} {path}", parts.method)
        }
    };

    let silent = shared.state.lock().unwrap().silent.contains(&what);
    let (exchange, names) = {
        let mut state = shared.state.lock().unwrap();
        let signer = state.signer(&parts, &body);
        let (node, signature) = match signer {
            Ok(node) => (node, Ok(())),
            Err(why) => (String::new(), Err(why)),
        };
        state.asked.push(Asked {
            what: what.clone(),
            node: node.clone(),
            headers: parts.headers.clone(),
            body: serde_json::from_slice(&body).unwrap_or(Value::Null),
        });
        let refusal = state.refuse.iter().rev().find(|(of, ..)| *of == what);
        if let Some((_, status, body)) = refusal {
            let status = StatusCode::from_u16(*status).unwrap();
            let body = match body {
                Value::String(xml) => xml.clone(),
                body => body.to_string(),
            };
            return (status, body).into_response();
        }
        if matches!(&signature, Err(why) if why == RETIRED) {
            if let Some((status, body)) = &state.unheld {
                let status = StatusCode::from_u16(*status).unwrap();
                return (status, body.to_string()).into_response();
            }
            // What AWS answers to a key that it does not take.
            let answer = &read("key-not-taken")[0].answer;
            let status = StatusCode::from_u16(answer["status"].as_u64().unwrap() as u16);
            return (status.unwrap(), answer["body"].to_string()).into_response();
        }
        if let Err(why) = signature {
            state.problems.push(format!("{what}: {why}"));
            return (
                StatusCode::FORBIDDEN,
                r#"{"__type":"InvalidSignatureException"}"#,
            )
                .into_response();
        }
        let Some(exchange) = shared.find(&mut state, &parts, &body) else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        match state.names(&what, &node, &parts, &body) {
            Ok(names) => (exchange, names),
            Err(why) => {
                state.problems.push(format!("{what}: {why}"));
                return StatusCode::BAD_REQUEST.into_response();
            }
        }
    };

    if silent {
        let mut answer = shared.answer.subscribe();
        let _ = answer.recv().await;
    }
    let answer = &shared.recorded[exchange].answer;
    if answer["status"] == 101 {
        let upgrade = WebSocketUpgrade::from_request_parts(&mut parts, &()).await;
        let path = parts.uri.path().to_owned();
        // Before the agent has the channel, so that nothing said once it has it is missed.
        let open = shared.open.subscribe();
        let shared = shared.clone();
        return upgrade.unwrap().on_upgrade(move |socket| async move {
            shared.channel(exchange, names, path, socket, open).await
        });
    }
    let body = match &answer["body"] {
        Value::String(xml) => filled_xml(xml, &names),
        Value::Null => String::new(),
        body => {
            let mut body = filled(body, &names);
            // Whether or not AWS said so when it was recorded.
            if let Some(rotate) = names.get("UpdateKeyPair") {
                body["UpdateKeyPair"] = rotate.clone();
            }
            if let Some(addresses) = names.get("addresses") {
                body["addresses"] = addresses.clone();
            }
            if let Some(asked) = names.get("asked") {
                body["asked"] = asked.clone();
            }
            body.to_string()
        }
    };
    let mut response = Response::builder().status(answer["status"].as_u64().unwrap() as u16);
    if let Some(kind) = answer["content-type"].as_str() {
        response = response.header("content-type", kind);
    }
    response.body(Body::from(body)).unwrap()
}

impl Shared {
    /// The recorded request that this one is, first one that was not replayed yet.
    fn find(&self, state: &mut Inner, parts: &Parts, body: &[u8]) -> Option<usize> {
        let mut request = http::Request::new(body.to_vec());
        *request.method_mut() = parts.method.clone();
        *request.uri_mut() = parts.uri.clone();
        *request.headers_mut() = parts.headers.clone();
        // These are of the connection, and the last is checked by itself.
        for name in ["host", "accept", "content-length", "user-agent"] {
            request.headers_mut().remove(name);
        }
        let agent = parts.headers.get("user-agent").cloned();
        let pinned = include_str!("../../../zae-tunnel-core/upstream/aws-agent/version.txt").trim();
        if agent.is_none_or(|agent| agent != format!("zae-tunnel-agent/{pinned}").as_str()) {
            state
                .problems
                .push("the agent does not say who it is".into());
        }
        let request = recording::request(&request);
        let same = |exchange: &usize| same(&self.recorded[*exchange].request, &request);
        let same: Vec<_> = (0..self.recorded.len()).filter(same).collect();
        let mut fresh = same.iter().copied();
        let fresh = fresh.find(|exchange| !state.replayed.contains(exchange));
        let found = fresh.or(same.last().copied());
        match found {
            Some(found) => {
                state.replayed.insert(found);
            }
            None => state.problems.push(format!("not as recorded: {request}")),
        }
        found
    }

    /// Plays a WebSocket.
    async fn channel(
        &self,
        exchange: usize,
        names: Names,
        path: String,
        mut socket: WebSocket,
        mut open: broadcast::Receiver<Act>,
    ) {
        let id = path.rsplit('/').next().unwrap_or_default().to_owned();
        let control = path.starts_with("/v1/control-channel/");
        let mut opened = false;
        // What is said to a control channel, said once the agent has opened it. The agent
        // tells that it is online once it has sent its first frame
        // (`src/tunnel.rs`, `listen`), which on a busy machine can be before that frame is
        // read here.
        let mut held = Vec::new();
        let mut frames = self.recorded[exchange].frames.iter().peekable();
        // The client's end of the session, once a test joins one to it.
        let mut client = match control {
            true => None,
            false => self.joined.lock().unwrap().remove(&id),
        };
        loop {
            if let Some(frame) = frames.peek().and_then(|frame| frame.get("service")) {
                let sent = message(frame, &names);
                let _ = socket.send(Message::Binary(sent.into())).await;
                frames.next();
                continue;
            }
            if opened {
                for (kind, payload) in mem::take(&mut held) {
                    let _ = socket
                        .send(Message::Binary(framed(kind, 0, &payload).into()))
                        .await;
                }
            }
            tokio::select! {
                // What the client sends crosses to the agent as it was sent, once the agent
                // has opened its channel, but for the text that opens the client's, which is
                // for the stand-in: the session's own messages are binary.
                received = async { client.as_mut().expect("it is there").recv().await },
                    if client.is_some() && opened =>
                {
                    match received {
                        Some(Ok(Message::Binary(bytes))) => {
                            let _ = socket.send(Message::Binary(bytes)).await;
                        }
                        Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                        Some(Ok(_)) => {}
                    }
                }
                act = open.recv() => match act {
                    Ok(Act::Join(session)) if !control && session == id && client.is_none() => {
                        client = self.joined.lock().unwrap().remove(&id);
                    }
                    Ok(Act::Join(_)) => {}
                    Ok(Act::Say(kind, payload)) if control => held.push((kind, payload)),
                    Ok(Act::Hang) if control => {
                        self.state.lock().unwrap().online.remove(&id);
                        sleep(Duration::from_secs(3600)).await;
                    }
                    Ok(Act::Say(..) | Act::Hang) => {}
                    Ok(Act::Drop) | Err(_) => break,
                },
                received = socket.recv() => {
                    let frame = match received {
                        Some(Ok(Message::Text(text))) => Frame::Text(text.to_string()),
                        Some(Ok(Message::Binary(bytes))) => Frame::Binary(bytes),
                        Some(Ok(Message::Close(_))) => {
                            let mut state = self.state.lock().unwrap();
                            state.goodbyes += usize::from(control);
                            break;
                        }
                        Some(Ok(_)) => continue,
                        Some(Err(_)) | None => break,
                    };
                    // Once the agent's channel is open, what it sends crosses to a client
                    // that is joined to it as it was sent, and is not compared with what
                    // was recorded: it is of the session, which no recording holds.
                    if let (true, Some(client), Frame::Binary(bytes)) =
                        (opened, client.as_mut(), &frame)
                    {
                        let _ = client.send(Message::Binary(bytes.clone())).await;
                        continue;
                    }
                    let mut state = self.state.lock().unwrap();
                    state.sent(&path, &frame, !opened);
                    if control && !opened {
                        state.online.insert(id.clone());
                    }
                    opened = true;
                    if !control {
                        let said = recording::frame(&frame);
                        let said = said["payload"]["SessionState"].as_str().unwrap_or("open");
                        state.sessions.entry(id.clone()).or_default().push(said.to_owned());
                    }
                    let recorded = frames.peek().and_then(|frame| frame.get("agent"));
                    let frame = recording::frame(&frame);
                    state.failed += usize::from(frame["type"] == "agent_task_complete");
                    if recorded == Some(&frame) {
                        frames.next();
                    } else if !self.recorded.iter().any(|it| it.frames.iter().any(|it| it["agent"] == frame)) {
                        // What the test said led to it, and so it is in no order.
                        state.problems.push(format!("not as recorded: {frame}"));
                    }
                }
            }
        }
        if control {
            self.state.lock().unwrap().online.remove(&id);
        }
    }
}

/// Whether a request is one that was recorded. A report has the services of the device it is
/// of, however many, and each is as one that was recorded, to whichever port; and the
/// encryption protocols that its tunnel accepts, some of those that were recorded, in their
/// order, as a tunnel that its device set to `hybrid` reports the second alone.
fn same(recorded: &Value, request: &Value) -> bool {
    let protocols = |request: &Value| match request.pointer("/body/protocols") {
        Some(Value::Array(protocols)) => protocols.clone(),
        _ => Vec::new(),
    };
    let (accepted, offered) = (protocols(request), protocols(recorded));
    let mut in_order = offered.iter();
    let some_of = accepted.iter().all(|it| in_order.any(|was| was == it));
    if !(some_of && accepted.is_empty() == offered.is_empty()) {
        return false;
    }
    let without_services = |request: &Value| {
        let mut request = request.clone();
        // What a report of this release says that the recordings are from before.
        if let Some(Value::Object(body)) = request.get_mut("body") {
            body.remove("answered");
            body.remove("protocols");
        }
        let mut services = match request.pointer_mut("/body/services") {
            Some(Value::Array(services)) => mem::take(services),
            _ => Vec::new(),
        };
        for service in &mut services {
            if service["port"].is_u64() {
                service["port"] = json!("<port>");
            }
            if let Value::Object(service) = service {
                service.remove("added");
            }
        }
        (request, services)
    };
    let (recorded, recorded_services) = without_services(recorded);
    let (request, services) = without_services(request);
    recorded == request && services.iter().all(|it| recorded_services.contains(it))
}

impl Inner {
    /// The node that signed a request, or nobody for one that a device sends before it is
    /// a node.
    fn signer(&mut self, parts: &Parts, body: &[u8]) -> Result<String, String> {
        let header = |name: &str| {
            let value = parts.headers.get(name);
            let value = value.and_then(|value| value.to_str().ok());
            value.ok_or_else(|| format!("no {name}"))
        };
        let Ok(authorization) = header("authorization") else {
            return match header("x-amz-target") {
                Ok("AmazonSSM.RegisterManagedInstance") => Ok(String::new()),
                _ => Err("not signed".into()),
            };
        };
        let parameters = authorization.strip_prefix("AWS4-HMAC-SHA256 ");
        let parameters: HashMap<_, _> = parameters
            .ok_or("no such algorithm")?
            .split(", ")
            .filter_map(|parameter| parameter.split_once('='))
            .collect();
        let parameter = |name: &str| parameters.get(name).copied().ok_or(format!("no {name}"));
        let names = parameter("SignedHeaders")?;
        let signature = parameter("Signature")?;
        self.secrets.push(signature.to_owned());
        let (who, scope) = parameter("Credential")?.split_once('/').ok_or("no scope")?;
        let [date, region, service, version] = scope.split('/').collect::<Vec<_>>()[..] else {
            return Err("no scope".into());
        };
        let time = header("x-amz-date")?;
        if !time.starts_with(date) || (region, version) != ("us-east-1", "aws4_request") {
            return Err(format!("the scope is {scope}"));
        }
        let expected = match parts.uri.path() {
            "/" => "ssm",
            "/report" | "/deregister" => "execute-api",
            _ => "ssmmessages",
        };
        if service != expected {
            return Err(format!("signed for {service}"));
        }

        let mut lines = String::new();
        for name in names.split(';') {
            lines += &format!("{name}:{}\n", header(name)?.trim());
        }
        for needed in ["host", "x-amz-date"] {
            if !names.split(';').any(|name| name == needed) {
                return Err(format!("{needed} is not signed"));
            }
        }
        // Its names are in their order, and all of its characters are plain.
        let mut query: Vec<_> = parts.uri.query().unwrap_or_default().split('&').collect();
        query.sort();
        let canonical = format!(
            "{}\n{}\n{}\n{lines}\n{names}\n{}",
            parts.method,
            parts.uri.path().replace('@', "%40"),
            query.join("&"),
            hex(&Sha256::digest(body)),
        );
        let digest = hex(&Sha256::digest(canonical));
        let to_sign = format!("AWS4-HMAC-SHA256\n{time}\n{scope}\n{digest}");

        if let Some((public, _)) = self.nodes.get(who) {
            let signature = BASE64_STANDARD.decode(signature).map_err(|_| "no base64")?;
            let signature = Signature::try_from(&*signature).map_err(|_| "no signature")?;
            if signed_by(public, &to_sign, &signature) {
                return Ok(who.to_owned());
            }
            let retired = self.retired.get(who).into_iter().flatten();
            let mut others = retired.chain(&self.strangers);
            if others.any(|other| signed_by(other, &to_sign, &signature)) {
                return Err(RETIRED.into());
            }
            return Err("the node's signature is wrong".into());
        }
        let Some((node, secret, token)) = self.roles.get(who) else {
            return Err(format!("nobody is {who}"));
        };
        if header("x-amz-security-token")? != token {
            return Err("the session token is another".into());
        }
        let key = format!("AWS4{secret}").into_bytes();
        let key = [date, region, service, version]
            .iter()
            .fold(key, |key, part| authenticated(&key, part));
        match hex(&authenticated(&key, &to_sign)) == signature {
            true => Ok(node.clone()),
            false => Err("the role's signature is wrong".into()),
        }
    }

    /// Makes what a call is answered with.
    fn names(
        &mut self,
        what: &str,
        node: &str,
        parts: &Parts,
        body: &[u8],
    ) -> Result<Names, String> {
        let body: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
        let text = |name: &str| body[name].as_str().unwrap_or_default().to_owned();
        let path = parts.uri.path();
        let id = path.rsplit('/').next().unwrap_or_default();
        let mut names = Names::new();
        match what {
            "RegisterManagedInstance" => {
                let (public, fingerprint) = (text("PublicKey"), text("Fingerprint"));
                self.secrets.push(text("ActivationCode"));
                self.secrets.push(text("ActivationId"));
                self.secrets.push(fingerprint.clone());
                self.made += 1;
                let id = format!("mi-0123456789abcde{:02}", self.made);
                self.nodes.insert(id.clone(), (public, fingerprint));
                names.insert("InstanceId", json!(id));
            }
            "RequestManagedInstanceRoleToken" => {
                let fingerprint = self.nodes.get(node).map(|(_, fingerprint)| fingerprint);
                if fingerprint != Some(&text("Fingerprint")) {
                    return Err("the fingerprint is another".into());
                }
                let (id, secret, token) =
                    (self.make("ASIA"), self.make("secret"), self.make("session"));
                let role = (node.to_owned(), secret.clone(), token.clone());
                self.roles.insert(id.clone(), role);
                let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
                let expires = now.as_secs() + self.lifetime.unwrap_or(3600);
                names.insert("AccessKeyId", json!(id));
                names.insert("SecretAccessKey", json!(secret));
                names.insert("SessionToken", json!(token));
                names.insert("TokenExpirationDate", json!(expires as f64));
                names.insert("UpdateKeyPair", json!(self.rotate > 0));
                self.rotate = self.rotate.saturating_sub(1);
            }
            "UpdateManagedInstancePublicKey" => {
                let (public, _) = self.nodes.get_mut(node).ok_or("nobody is the node")?;
                let old = mem::replace(public, text("NewPublicKey"));
                self.retired.entry(node.to_owned()).or_default().push(old);
            }
            "UpdateInstanceInformation" => {
                if text("InstanceId") != node {
                    return Err("the node is another".into());
                }
            }
            "POST deregister" => {
                names.insert("tunnel", json!(text("tunnel")));
            }
            "POST report" => {
                let lowest = self.lowest.as_deref();
                let lowest = lowest.unwrap_or(env!("CARGO_PKG_VERSION"));
                names.insert("lowest_agent_version", json!(lowest));
                if let Some(addresses) = &self.addresses {
                    names.insert("addresses", json!(addresses));
                }
                let answered = body["answered"].as_array().cloned().unwrap_or_default();
                for answer in answered {
                    let id = &answer["id"];
                    if self.asks.iter().any(|it| it["id"] == *id) {
                        self.asks.retain(|it| it["id"] != *id);
                        self.answers.push(answer);
                    }
                }
                if !self.asks.is_empty() {
                    names.insert("asked", json!(self.asks));
                }
            }
            "POST control-channel" | "POST data-channel" => {
                let token = self.make("token");
                self.tokens.insert(token.clone(), path.to_owned());
                names.insert("TokenValue", json!(token));
            }
            _ => {
                names.insert("InstanceId", json!(node));
                self.made += 1;
                let session = format!("someone@example.com-{}", self.made);
                names.insert("SessionId", json!(session));
            }
        }
        if path.starts_with("/v1/control-channel/") && id != node {
            return Err("the node is another".into());
        }
        Ok(names)
    }

    /// Checks what a frame says that a recording leaves out.
    fn sent(&mut self, path: &str, frame: &Frame, first: bool) {
        if !first {
            return;
        }
        let Frame::Text(text) = frame else {
            return self.problems.push("a channel does not open in text".into());
        };
        let open: Value = serde_json::from_str(text).unwrap();
        let token = open["TokenValue"].as_str().unwrap_or_default();
        if self.tokens.get(token).map(String::as_str) != Some(path) {
            self.problems.push(format!("the token is not {path}'s"));
        }
        let pinned = include_str!("../../../zae-tunnel-core/upstream/aws-agent/version.txt").trim();
        if path.starts_with("/v1/control-channel/") && open["AgentVersion"] != pinned {
            self.problems.push("the agent's version is another".into());
        }
    }
}

/// A recorded message as it crosses the wire.
fn message(recorded: &Value, names: &Names) -> Vec<u8> {
    let payload = filled(&recorded["payload"], names);
    let flags = recorded["flags"].as_u64().unwrap();
    framed(recorded["type"].as_str().unwrap(), flags, &payload)
}

/// A message as AWS frames it: all numbers big-endian.
fn framed(kind: &str, flags: u64, payload: &Value) -> Vec<u8> {
    carrying(kind, flags, 0, payload.to_string().as_bytes())
}

/// A message with this payload, of this type.
pub fn carrying(kind: &str, flags: u64, payload_type: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = 116u32.to_be_bytes().to_vec();
    bytes.extend(format!("{kind:32}").bytes());
    bytes.extend(1u32.to_be_bytes());
    bytes.extend(1_764_650_698_151u64.to_be_bytes());
    bytes.extend(0u64.to_be_bytes());
    bytes.extend(flags.to_be_bytes());
    bytes.extend([7; 16]);
    bytes.extend(Sha256::digest(payload));
    bytes.extend(payload_type.to_be_bytes());
    bytes.extend((payload.len() as u32).to_be_bytes());
    bytes.extend(payload);
    bytes
}

/// What is recorded, with something in place of each name that stands for something.
fn filled(recorded: &Value, names: &Names) -> Value {
    match recorded {
        Value::Object(fields) => {
            let filled = |(name, value): (&String, &Value)| match names.get(&**name) {
                Some(made) if !made.is_string() => (name.clone(), made.clone()),
                _ => (name.clone(), self::filled(value, names)),
            };
            fields.iter().map(filled).collect()
        }
        Value::Array(values) => values.iter().map(|value| filled(value, names)).collect(),
        Value::String(text) => match text.strip_prefix('<').and_then(|it| it.strip_suffix('>')) {
            Some(name) => names
                .get(name)
                .cloned()
                .unwrap_or(json!(format!("a {name}"))),
            // A document inside the document.
            None => match serde_json::from_str::<Value>(text) {
                Ok(inner @ Value::Object(_)) => json!(filled(&inner, names).to_string()),
                _ => json!(text),
            },
        },
        other => other.clone(),
    }
}

fn filled_xml(recorded: &str, names: &Names) -> String {
    let mut filled = recorded.to_owned();
    for (name, made) in names {
        filled = filled.replace(&format!("({name})"), made.as_str().unwrap_or_default());
    }
    filled
}

/// Why a node's request is refused that is signed with a key it had before.
const RETIRED: &str = "signed with a key that the node had before";

/// Whether a node's key, as AWS takes its public half, made a signature.
fn signed_by(public: &str, to_sign: &str, signature: &Signature) -> bool {
    let public = BASE64_STANDARD.decode(public).unwrap();
    let public = PublicKey::from_public_key_der(&public).unwrap();
    let verifier = VerifyingKey::<Sha256>::new_with_salt_len(public, 32);
    verifier.verify(to_sign.as_bytes(), signature).is_ok()
}

fn authenticated(key: &[u8], text: &str) -> Vec<u8> {
    let key = hmac::Key::new(hmac::HMAC_SHA256, key);
    hmac::sign(&key, text.as_bytes()).as_ref().to_vec()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
