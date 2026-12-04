//! Both ends of a session, and the broker between them.

use std::{
    collections::{BTreeMap, HashMap},
    net::SocketAddr,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Router,
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{
    Engine,
    prelude::{BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD},
};
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::{
    net::{TcpListener, TcpStream},
    sync::watch,
    time::{sleep, timeout},
};
use tokio_tungstenite::tungstenite::handshake::server;
use zae_tunnel_agent::{Event, OwnList, Registration, Server, Service, Settings, Started, Tunnels};
use zae_tunnel_client::{AccessToken, Client};
use zae_tunnel_core::{
    grant::{Grant, GrantKey, Protocol, PublicKey, signed},
    session::Frame,
    tunnel::{Input, Role, SecretKey},
};
use zae_tunnel_native::{
    Watch, WebSocket,
    driver::{self, Driver, Link},
};
use zae_tunnel_test_app::{Ports, TestApp};
use zae_tunnel_types::{Mapping, Mappings, TunnelId};

/// The tunnel's encryption key.
const KEY: [u8; 32] = [9; 32];

/// How long what is to happen may take.
const PATIENCE: Duration = Duration::from_secs(20);

pub struct Ends {
    pub client: Client,
    pub app: TestApp,
    /// The box's list of mappings.
    list: Arc<OwnList>,
    mappings: watch::Sender<Option<Mappings>>,
    broker: Broker,
    _home: TempDir,
}

/// What stands in for a broker.
#[derive(Clone)]
struct Broker(Arc<Mutex<Inner>>);

pub struct Inner {
    /// The sessions that it was asked for, as they were asked for.
    pub asked: Vec<Value>,
    /// How often its keys were asked for.
    pub keys_asked: usize,
    /// How many of those calls fail, from now.
    pub keys_fail: usize,
    /// Nobody is at the other end of a session.
    pub unserved: bool,
    /// The number of the key that it signs with, and of those that it shows.
    pub signs_with: u8,
    pub shows: Vec<u8>,
    /// The further grants that it was asked for, and the checks, likewise.
    pub further: Vec<Value>,
    pub checked: Vec<Value>,
    /// What it answers the next call of a path, in place of what it should.
    pub refusals: HashMap<&'static str, (u16, Value)>,
    /// It gives no further grant, as it does where the mapping is gone.
    pub gives_no_more: bool,
    /// Whose each session is, and the key of its client.
    clients: HashMap<String, (String, PublicKey)>,
    /// How long a grant holds, from now.
    pub grant_holds: i64,
    /// The mapping that its grants are for, if it is not the one that is asked for.
    pub grants: Option<String>,
    /// Where its sessions' streams are.
    streams: Option<SocketAddr>,
    /// What the document of each session that is started from now on says of the port.
    properties: BTreeMap<String, String>,
    /// What is told of the agent.
    pub events: Vec<Event>,
    crossed: Crossed,
    /// Ends every session's connection.
    cut: watch::Sender<u32>,
}

/// What crossed the client's socket, both ways: each message's own bytes, which are
/// what the socket carries but for the mask that a WebSocket puts on them.
#[derive(Clone, Default)]
pub struct Crossed(pub Vec<(bool, Frame)>);

impl Crossed {
    pub fn bytes(&self) -> usize {
        self.0.iter().map(|(_, frame)| content(frame).len()).sum()
    }

    pub fn has(&self, part: &[u8]) -> bool {
        let mut frames = self.0.iter().map(|(_, frame)| content(frame));
        frames.any(|frame| frame.windows(part.len()).any(|window| window == part))
    }

    /// The messages of AWS's protocol that an end sent, as they crossed.
    pub fn messages(&self, by_client: bool) -> Vec<Bytes> {
        let of = self.0.iter().filter(|(by, _)| *by == by_client);
        let messages = of.filter_map(|(_, frame)| match frame {
            Frame::Binary(bytes) => Some(bytes.clone()),
            Frame::Text(_) => None,
        });
        messages.collect()
    }
}

pub fn content(frame: &Frame) -> &[u8] {
    match frame {
        Frame::Text(text) => text.as_bytes(),
        Frame::Binary(bytes) => bytes,
    }
}

/// Bytes that are as good as random, and the same each time.
pub fn payload(length: usize) -> Vec<u8> {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state.to_be_bytes()[3]
    };
    (0..length).map(|_| next()).collect()
}

pub fn settings() -> Settings {
    Settings {
        retry: Duration::from_millis(20),
        unreachable: Duration::from_millis(200),
        settle: Duration::from_millis(50),
        ..Settings::default()
    }
}

impl Ends {
    pub async fn start() -> Ends {
        Ends::with(settings()).await
    }

    pub async fn with(settings: Settings) -> Ends {
        let broker = Broker(Arc::new(Mutex::new(Inner {
            asked: Vec::new(),
            keys_asked: 0,
            keys_fail: 0,
            unserved: false,
            signs_with: 1,
            shows: vec![1],
            further: Vec::new(),
            checked: Vec::new(),
            refusals: HashMap::new(),
            gives_no_more: false,
            clients: HashMap::new(),
            grant_holds: 3600,
            grants: None,
            streams: None,
            properties: BTreeMap::new(),
            events: Vec::new(),
            crossed: Crossed::default(),
            cut: watch::channel(0).0,
        })));
        let url = broker.start().await;

        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("tunnels");
        std::fs::create_dir_all(folder.join("tunnel-1")).unwrap();
        let list = Arc::new(Tunnels::new(folder).mappings(&TunnelId::new("tunnel-1")));
        let registration = Registration {
            tunnel: TunnelId::new("tunnel-1"),
            name: "home".parse().unwrap(),
            broker: url.clone(),
            region: "us-east-1".into(),
            instance_id: "mi-0123456789abcdef0".into(),
            fingerprint: String::new(),
            private_key: String::new(),
            encryption_key: BASE64_STANDARD.encode(KEY),
        };
        let (mappings, changes) = watch::channel(None);
        let told = broker.clone();
        let report = Arc::new(move |_: &str, event: &Event| {
            told.state().events.push(event.clone());
        });
        let service = Service::aws().unwrap();
        let server = Server::new(
            &registration,
            service,
            settings,
            report,
            list.clone(),
            changes,
        );
        let server = Arc::new(server.unwrap());
        broker.serve_streams(server.clone()).await;

        Ends {
            client: client(&url),
            app: TestApp::start(Ports::default()).await.unwrap(),
            list,
            mappings,
            broker,
            _home: home,
        }
    }

    pub fn state(&self) -> MutexGuard<'_, Inner> {
        self.broker.state()
    }

    /// A client that shares nothing with the other, since no token says whose it is.
    pub fn another_client(&self) -> Client {
        client(self.client.broker())
    }

    /// A client of a person's.
    pub fn client_of(&self, person: &str) -> Client {
        self.client_with(token(person, person))
    }

    pub fn client_with(&self, token: String) -> Client {
        let token = move || std::future::ready(Ok(AccessToken::new(token.clone())));
        Client::new(self.client.broker(), token).unwrap()
    }

    /// Adds a mapping of this name to the test app's service of the same name.
    pub async fn maps_to_app(&self, name: &str) {
        let address = match name {
            "echo" => self.app.echo,
            "source" => self.app.source,
            "sink" => self.app.sink,
            _ => self.app.http,
        };
        self.maps(name, &address.to_string());
    }

    /// Adds a mapping, as a command at the box does.
    pub fn maps(&self, name: &str, target: &str) {
        let mapping = Mapping {
            name: name.parse().unwrap(),
            target: target.parse().unwrap(),
        };
        self.list.change(|all| all.add(mapping)).unwrap();
        self.tell();
    }

    /// Removes a mapping, and tells nobody.
    pub fn unmaps(&self, name: &str) {
        let name = name.parse().unwrap();
        self.list.change(|all| all.remove(&name)).unwrap();
    }

    /// Turns plain access to a mapping on or off, as a command at the box does.
    pub fn plain_access(&self, name: &str, on: bool) {
        self.list.set_plain(&name.parse().unwrap(), on).unwrap();
    }

    /// What the agent's look at the list tells.
    pub fn tell(&self) {
        self.mappings.send_replace(Some(self.list.read().unwrap()));
    }

    /// What crossed so far.
    pub fn crossed(&self) -> Crossed {
        self.state().crossed.clone()
    }

    /// Waits for an event of the agent's.
    pub async fn event(&self, what: &str, event: impl Fn(&Event) -> bool) -> Event {
        let found = async {
            loop {
                let found = self.state().events.iter().find(|it| event(it)).cloned();
                match found {
                    Some(event) => return event,
                    None => sleep(Duration::from_millis(10)).await,
                }
            }
        };
        let found = timeout(PATIENCE, found).await;
        found.unwrap_or_else(|_| panic!("no {what}: {:?}", self.state().events))
    }

    /// A session that somebody started without the broker, at its client's end: with a
    /// grant of the broker's all the same, or with none.
    pub async fn bypassing(&self, grant: Option<&str>) -> (Link, Driver, WebSocket) {
        let version = "1.2.896.0".into();
        let role = Role::Client { version };
        let (link, driver) = driver::session(role, Default::default());
        if let Some(mapping) = grant {
            let grant = &self.state().grant(mapping, link.client_key().unwrap());
            let tunnel_key = SecretKey::new(KEY).public();
            driver.handle(Input::Grant { grant, tunnel_key });
        }
        let socket = self.stranger().await;
        driver.handle(Input::Connected { token: "a-token" });
        (link, driver, socket)
    }

    /// The client's end of a session that somebody started without the broker, with a
    /// document that has these properties.
    pub async fn session_with(&self, properties: &[(&str, &str)]) -> WebSocket {
        self.documents_say(properties);
        self.stranger().await
    }

    /// The document of each session that is started from now on has these properties.
    pub fn documents_say(&self, properties: &[(&str, &str)]) {
        let properties = properties.iter();
        let properties = properties.map(|(name, value)| ((*name).into(), (*value).into()));
        self.state().properties = properties.collect();
    }

    async fn stranger(&self) -> WebSocket {
        let address = self.state().streams.unwrap();
        let connection = TcpStream::connect(address).await.unwrap();
        let url = self.state().stream("session-of-a-stranger");
        let opened = tokio_tungstenite::client_async(url, connection).await;
        WebSocket::client(opened.unwrap().0.into_inner()).await
    }

    /// The connection of each session is gone.
    pub fn cut(&self) {
        self.state().cut.send_modify(|cut| *cut += 1);
    }
}

/// A token that says it is a person's, and whose the broker finds it to be: `nobody` has
/// none that holds.
pub fn token(says: &str, is: &str) -> String {
    let claims = BASE64_URL_SAFE_NO_PAD.encode(json!({"sub": says}).to_string());
    format!("e30.{claims}.{is}")
}

fn client(url: &str) -> Client {
    let token = || async { Ok(AccessToken::new("the-access-token")) };
    Client::new(url, token).unwrap()
}

impl Inner {
    /// A grant for a mapping, to whoever holds a key.
    pub fn grant(&self, mapping: &str, client_key: PublicKey) -> String {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let grant = Grant {
            tunnel: "tunnel-1".into(),
            mapping: self.grants.as_deref().unwrap_or(mapping).into(),
            owner: "owner-1".into(),
            client_key,
            protocol: Protocol::NoiseIk,
            expires: now.as_secs().saturating_add_signed(self.grant_holds),
        };
        let input = grant.signing_input(&key_id(self.signs_with));
        let signature: Signature = key(self.signs_with).sign(input.as_bytes());
        signed(&input, &signature.to_bytes().into())
    }

    /// Where a session of the stand-in has its stream.
    pub fn stream(&self, session: &str) -> String {
        let streams = self.streams.unwrap();
        format!("ws://{streams}/v1/data-channel/{session}?role=publish_subscribe")
    }
}

/// The broker's key of a number.
fn key(number: u8) -> SigningKey {
    SigningKey::from_slice(&[number; 32]).unwrap()
}

impl Broker {
    fn state(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap()
    }

    async fn start(&self) -> String {
        let app = Router::new()
            .route("/check", post(check))
            .route("/sessions", post(session))
            .route("/grants", post(further))
            .route("/.well-known/jwks.json", get(keys))
            .with_state(self.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        url
    }

    /// Hands the WebSocket of each session to the agent.
    async fn serve_streams(&self, server: Arc<Server>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        self.state().streams = Some(listener.local_addr().unwrap());
        let broker = self.clone();
        tokio::spawn(async move {
            while let Ok((connection, _)) = listener.accept().await {
                let (broker, server) = (broker.clone(), server.clone());
                tokio::spawn(async move {
                    let mut session = String::new();
                    let path = |request: &server::Request, response| {
                        let path = request.uri().path();
                        session = path.rsplit('/').next().unwrap_or_default().to_owned();
                        Ok::<server::Response, server::ErrorResponse>(response)
                    };
                    let accepted = tokio_tungstenite::accept_hdr_async(connection, path).await;
                    // Nothing follows the request before its answer.
                    let connection = accepted.unwrap().into_inner();
                    let tap = Tap(broker.clone());
                    let socket = WebSocket::server(connection).await.watched(Box::new(tap));
                    if broker.state().unserved {
                        return std::future::pending().await;
                    }
                    let mut cut = broker.state().cut.subscribe();
                    cut.mark_unchanged();
                    let started = Started {
                        session_id: session,
                        properties: broker.state().properties.clone(),
                    };
                    let open = async |_| Ok((socket, "the-agents-token".to_owned()));
                    tokio::select! {
                        _ = server.serve(started, open) => {}
                        _ = cut.changed() => {}
                    }
                });
            }
        });
    }
}

struct Tap(Broker);

impl Watch for Tap {
    fn sent(&self, frame: &Frame) {
        self.0.state().crossed.0.push((false, frame.clone()));
    }

    fn received(&self, frame: &Frame) {
        self.0.state().crossed.0.push((true, frame.clone()));
    }

    fn closed(&self, _: bool) {}
}

/// Who asks, and what, or what they are answered in place of what they should be.
fn asked(
    state: &mut Inner,
    path: &'static str,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<(String, Value), Response> {
    let bearer = headers["authorization"].to_str().unwrap();
    let person = match bearer.rsplit_once('.') {
        None if bearer == "Bearer the-access-token" => "owner-1",
        Some((_, person)) if person != "nobody" => person,
        _ => return Err(StatusCode::UNAUTHORIZED.into_response()),
    };
    let asked: Value = serde_json::from_slice(body).unwrap();
    match path {
        "/sessions" => &mut state.asked,
        "/grants" => &mut state.further,
        _ => &mut state.checked,
    }
    .push(asked.clone());
    match state.refusals.remove(path) {
        None => Ok((person.to_owned(), asked)),
        Some((status, refusal)) => {
            let status = StatusCode::from_u16(status).unwrap();
            Err((status, refusal.to_string()).into_response())
        }
    }
}

async fn check(State(broker): State<Broker>, headers: HeaderMap, body: Bytes) -> Response {
    match asked(&mut broker.state(), "/check", &headers, &body) {
        Ok((_, asked)) => asked.to_string().into_response(),
        Err(refusal) => refusal,
    }
}

async fn further(State(broker): State<Broker>, headers: HeaderMap, body: Bytes) -> Response {
    let mut state = broker.state();
    let (person, asked) = match asked(&mut state, "/grants", &headers, &body) {
        Ok(asked) => asked,
        Err(refusal) => return refusal,
    };
    let (owner, client_key) = &state.clients[asked["session"].as_str().unwrap()];
    if *owner != person {
        let refusal = json!({"error": "no_such_session", "message": "why"});
        return (StatusCode::NOT_FOUND, refusal.to_string()).into_response();
    }
    let client_key = *client_key;
    if state.gives_no_more {
        let refusal = json!({"error": "no_such_mapping", "message": "why"});
        return (StatusCode::NOT_FOUND, refusal.to_string()).into_response();
    }
    let grant = state.grant(asked["mapping"].as_str().unwrap(), client_key);
    (StatusCode::CREATED, json!({"grant": grant}).to_string()).into_response()
}

async fn session(State(broker): State<Broker>, headers: HeaderMap, body: Bytes) -> Response {
    let mut state = broker.state();
    let (person, asked) = match asked(&mut state, "/sessions", &headers, &body) {
        Ok(asked) => asked,
        Err(refusal) => return refusal,
    };
    let client_key = serde_json::from_value(asked["client_key"].clone()).unwrap();
    let grant = state.grant(asked["mapping"].as_str().unwrap(), client_key);
    let session = format!("session-{}", state.asked.len());
    let client = (person, client_key);
    state.clients.insert(session.clone(), client);
    let answer = json!({
        "session": session,
        "stream_url": state.stream(&session),
        "token": format!("the-token-of-{session}"),
        "grant": grant,
        "tunnel_key": SecretKey::new(KEY).public(),
    });
    (StatusCode::CREATED, answer.to_string()).into_response()
}

async fn keys(State(broker): State<Broker>) -> Response {
    let mut state = broker.state();
    state.keys_asked += 1;
    if state.keys_fail > 0 {
        state.keys_fail -= 1;
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let keys = state.shows.iter().map(|number| grant_key(*number));
    json!({"keys": keys.collect::<Vec<_>>()})
        .to_string()
        .into_response()
}

fn grant_key(number: u8) -> GrantKey {
    GrantKey::new(*key(number).verifying_key())
}

fn key_id(number: u8) -> String {
    grant_key(number).id().to_owned()
}
