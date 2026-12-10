//! Both ends of a session, and the broker between them.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    net::SocketAddr,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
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
    io::{DuplexStream, copy_bidirectional, duplex},
    net::{TcpListener, TcpStream},
    sync::{Mutex as AsyncMutex, mpsc, oneshot, watch},
    time::{sleep, timeout},
};
use tokio_tungstenite::tungstenite::handshake::server;
use zae_tunnel_agent::{
    Encryption, Event, OwnList, Registration, Remote, Server, Settings, Started, Tunnels,
};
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
use zae_tunnel_types::{Asked, AskedOf, Service, ServiceRequest, Services, TunnelId};

/// The tunnel's encryption key.
const KEY: [u8; 32] = [9; 32];

/// How long what is to happen may take.
const PATIENCE: Duration = Duration::from_secs(20);

pub struct Ends {
    pub client: Client,
    pub app: TestApp,
    /// The device's list of services.
    list: Arc<OwnList>,
    services: watch::Sender<Option<Services>>,
    /// What the agent is told that the tunnel requires of its sessions' encryption.
    encryption: watch::Sender<Encryption>,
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
    /// How many of the agent's further channels it fails, from now, once they connect.
    pub channels_fail: usize,
    /// How many of them it gives the agent, from now, and then loses at once.
    pub channels_lost: usize,
    /// Nobody is at the other end of a session.
    pub unserved: bool,
    /// The number of the key that it signs with, and of those that it shows.
    pub signs_with: u8,
    pub shows: Vec<u8>,
    /// The further grants that it was asked for, the checks, and the sessions to resume and
    /// to end, likewise.
    pub further: Vec<Value>,
    pub checked: Vec<Value>,
    pub resumed: Vec<Value>,
    pub terminated: Vec<Value>,
    /// The sessions that it ended at a client's call, each as it forgot it: at
    /// `/terminate`, or at `/resume` of one that is over, as the broker does (`resume` in
    /// `crates/zae-tunnel-broker/src/sessions.rs`).
    pub ended: Vec<String>,
    /// What it answers the next call of a path, in place of what it should.
    pub refusals: HashMap<&'static str, (u16, Value)>,
    /// It gives no further grant, as it does where the service is gone.
    pub gives_no_more: bool,
    /// The services of the tunnel, as the device last told them, which it lists.
    listed: Value,
    /// Whose each session is, the key of its client and its encryption protocol.
    clients: HashMap<String, (String, PublicKey, Protocol)>,
    /// The encryption protocols that the tunnel's agent reported, the best first, of which
    /// a session gets the first that its client offers, as the broker chooses
    /// (`crates/zae-tunnel-broker/src/sessions.rs`): all that it is told of what the tunnel
    /// requires of them, which `Ends::require` sets as the agent's report does. Set by
    /// itself, the agent's core accepts each of the core's, whatever this says.
    pub reported: Vec<Protocol>,
    /// What every client offers from now on, in place of what it does, as a client of an
    /// earlier release offers the first protocol alone.
    pub offers: Option<Vec<Protocol>>,
    /// The protocol that it grants from now on, whatever the tunnel accepts, as a broker
    /// that someone else controls may.
    pub grants_protocol: Option<Protocol>,
    /// The protocol of each session that it started, in order.
    pub granted: Vec<Protocol>,
    /// How long a grant holds, from now.
    pub grant_holds: i64,
    /// The service that its grants are for, if it is not the one that is asked for.
    pub grants: Option<String>,
    /// Where its sessions' streams are.
    streams: Option<SocketAddr>,
    /// What the document of each session that is started from now on says of the port.
    properties: BTreeMap<String, String>,
    /// What is told of the agent.
    pub events: Vec<Event>,
    /// The device answers nothing that its owner asks from elsewhere.
    pub offline: bool,
    /// What the owner asked of the tunnel's services from elsewhere, with the device's
    /// answers, which it lists.
    owner_asked: Vec<Asked>,
    /// The device's list, and what its agent is told of it, which the owner's changes
    /// from elsewhere reach.
    device: Option<(Arc<OwnList>, watch::Sender<Option<Services>>)>,
    crossed: Crossed,
    /// The sessions that an agent serves, and those that are over.
    served: HashMap<String, Served>,
    over: HashSet<String>,
    /// Drops every connection of a session's.
    drops: watch::Sender<u32>,
    /// Nothing crosses them.
    held: watch::Sender<bool>,
}

/// A session that an agent serves.
struct Served {
    /// Its further connections.
    connections: mpsc::UnboundedSender<WebSocket>,
    /// Tells the agent that it is over, once that is dropped.
    _over: oneshot::Sender<()>,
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
            channels_fail: 0,
            channels_lost: 0,
            unserved: false,
            signs_with: 1,
            shows: vec![1],
            further: Vec::new(),
            checked: Vec::new(),
            resumed: Vec::new(),
            terminated: Vec::new(),
            ended: Vec::new(),
            refusals: HashMap::new(),
            gives_no_more: false,
            listed: json!([]),
            reported: Encryption::Any.protocols(),
            offers: None,
            grants_protocol: None,
            granted: Vec::new(),
            clients: HashMap::new(),
            grant_holds: 3600,
            grants: None,
            streams: None,
            properties: BTreeMap::new(),
            events: Vec::new(),
            offline: false,
            owner_asked: Vec::new(),
            device: None,
            crossed: Crossed::default(),
            served: HashMap::new(),
            over: HashSet::new(),
            drops: watch::channel(0).0,
            held: watch::channel(false).0,
        })));
        let url = broker.start().await;

        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("tunnels");
        std::fs::create_dir_all(folder.join("tunnel-1")).unwrap();
        let list = Arc::new(Tunnels::new(folder).services(&TunnelId::new("tunnel-1")));
        let registration = Registration {
            tunnel: TunnelId::new("tunnel-1"),
            name: "home".parse().unwrap(),
            broker: url.clone(),
            region: "us-east-1".into(),
            instance_id: "mi-0123456789abcdef0".into(),
            fingerprint: String::new(),
            private_key: String::new(),
            next_private_key: None,
            encryption_key: BASE64_STANDARD.encode(KEY),
        };
        let (services, changes) = watch::channel(None);
        let (encryption, required) = watch::channel(Encryption::Any);
        broker.state().device = Some((list.clone(), services.clone()));
        let told = broker.clone();
        let report = Arc::new(move |_: &str, event: &Event| {
            told.state().events.push(event.clone());
        });
        let remote = Remote::aws().unwrap();
        let server = Server::new(
            &registration,
            remote,
            settings,
            report,
            list.clone(),
            changes,
            required,
        );
        let server = Arc::new(server.unwrap());
        broker.serve_streams(server.clone()).await;

        Ends {
            client: client(&url),
            app: TestApp::start(Ports::default()).await.unwrap(),
            list,
            services,
            encryption,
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

    /// Adds a service of this name at the test app's part of the same name.
    pub async fn add_app_service(&self, name: &str) {
        let address = match name {
            "echo" => self.app.echo,
            "source" => self.app.source,
            "sink" => self.app.sink,
            _ => self.app.http,
        };
        self.add_service(name, &address.to_string());
    }

    /// Adds a service, as a command at the device does.
    pub fn add_service(&self, name: &str, target: &str) {
        let service = Service::new(name.parse().unwrap(), target.parse().unwrap());
        self.list.change(|all| all.add(service)).unwrap();
        self.tell();
    }

    /// Lets the tunnel's owner add a service to a target from elsewhere, as a command at the
    /// device does.
    pub fn allow(&self, target: &str) {
        self.list.allow(&target.parse().unwrap()).unwrap();
    }

    /// Removes a service, and tells nobody.
    pub fn unmaps(&self, name: &str) {
        let name = name.parse().unwrap();
        self.list.change(|all| all.remove(&name)).unwrap();
    }

    /// Turns plain access to a service on or off, as a command at the device does.
    pub fn plain_access(&self, name: &str, on: bool) {
        self.list.set_plain(&name.parse().unwrap(), on).unwrap();
    }

    /// Requires this of the tunnel's sessions' encryption, as a command at the device does,
    /// and tells the agent and the broker, as the agent's next look and report do.
    pub fn require(&self, encryption: Encryption) {
        self.list.set_encryption(encryption).unwrap();
        let now = self.list.read_encryption().unwrap();
        self.encryption.send_replace(now);
        self.state().reported = now.protocols();
    }

    /// What the agent's look at the list tells.
    pub fn tell(&self) {
        let services = self.list.read().unwrap();
        self.state().listed = json!(services);
        self.services.send_replace(Some(services));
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
        if let Some(service) = grant {
            let client_key = link.client_key().unwrap();
            let grant = &self.state().grant(service, client_key, &Protocol::NoiseIk);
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
        self.named_session_with(properties).await.1
    }

    /// The same, with the session's id, by which its client connects to it again.
    pub async fn named_session_with(&self, properties: &[(&str, &str)]) -> (String, WebSocket) {
        self.documents_say(properties);
        self.named_stranger().await
    }

    /// The document of each session that is started from now on has these properties.
    pub fn documents_say(&self, properties: &[(&str, &str)]) {
        let properties = properties.iter();
        let properties = properties.map(|(name, value)| ((*name).into(), (*value).into()));
        self.state().properties = properties.collect();
    }

    async fn stranger(&self) -> WebSocket {
        self.named_stranger().await.1
    }

    async fn named_stranger(&self) -> (String, WebSocket) {
        // Each is a session of its own, which the stand-in does not take for another's
        // further connection.
        static STARTED: AtomicU64 = AtomicU64::new(0);
        let session = format!(
            "session-of-a-stranger-{}",
            STARTED.fetch_add(1, Ordering::Relaxed)
        );
        let socket = self.connect_to(&session).await;
        (session, socket)
    }

    /// A connection to a session's stream, which the agent of a session it serves takes
    /// for its next.
    pub async fn connect_to(&self, session: &str) -> WebSocket {
        let address = self.state().streams.unwrap();
        let connection = TcpStream::connect(address).await.unwrap();
        let url = self.state().stream(session);
        let opened = tokio_tungstenite::client_async(url, connection).await;
        WebSocket::client(opened.unwrap().0.into_inner()).await
    }

    /// Each session ends, as one does that somebody ends in the account.
    pub fn end_sessions(&self) {
        let mut state = self.state();
        let sessions: Vec<_> = state.served.keys().cloned().collect();
        sessions.iter().for_each(|session| state.end(session));
        state.drops.send_modify(|drops| *drops += 1);
    }

    /// The connections of each session are lost, and it goes on.
    pub fn drop_connections(&self) {
        self.state().drops.send_modify(|drops| *drops += 1);
    }

    /// Nothing crosses the connections that there are, or any other until `release`, when
    /// those that there were are lost.
    pub fn hold(&self) {
        self.state().held.send_replace(true);
    }

    pub fn release(&self) {
        self.state().held.send_replace(false);
    }

    /// Waits until something is so.
    pub async fn until(&self, what: &str, so: impl Fn(&Inner) -> bool) {
        let becomes = async {
            while !so(&self.state()) {
                sleep(Duration::from_millis(10)).await;
            }
        };
        let becomes = timeout(PATIENCE, becomes).await;
        becomes.unwrap_or_else(|_| panic!("not {what}"));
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
    /// A grant for a service, to whoever holds a key, for a session of an encryption
    /// protocol.
    pub fn grant(&self, service: &str, client_key: PublicKey, protocol: &Protocol) -> String {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let grant = Grant {
            tunnel: "tunnel-1".into(),
            service: self.grants.as_deref().unwrap_or(service).into(),
            owner: "owner-1".into(),
            client_key,
            protocol: protocol.clone(),
            expires: now.as_secs().saturating_add_signed(self.grant_holds),
        };
        let input = grant.signing_input(&key_id(self.signs_with));
        let signature: Signature = key(self.signs_with).sign(input.as_bytes());
        signed(&input, &signature.to_bytes().into())
    }

    /// What crossed so far.
    pub fn crossed(&self) -> &Crossed {
        &self.crossed
    }

    /// The sessions that an agent serves.
    pub fn service_at(&self) -> Vec<&String> {
        self.served.keys().collect()
    }

    fn end(&mut self, session: &str) {
        self.served.remove(session);
        self.over.insert(session.to_owned());
    }

    /// Ends a session at a client's call, and forgets it.
    fn forget(&mut self, session: String) {
        self.end(&session);
        self.ended.push(session);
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
            .route("/tunnels", get(tunnels))
            .route("/check", post(check))
            .route("/sessions", post(session))
            .route("/grants", post(further))
            .route("/resume", post(resume))
            .route("/terminate", post(terminate))
            .route("/services", post(ask))
            .route("/.well-known/jwks.json", get(keys))
            .with_state(self.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        url
    }

    /// Hands the WebSockets of each session to the agent.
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
                    let connection = broker.relayed(connection);
                    let accepted = tokio_tungstenite::accept_hdr_async(connection, path).await;
                    // Nothing follows the request before its answer. It may be lost.
                    let Ok(accepted) = accepted else {
                        return;
                    };
                    let tap = Tap(broker.clone());
                    let socket = WebSocket::server(accepted.into_inner()).await;
                    broker.connected(&server, session, socket.watched(Box::new(tap)));
                });
            }
        });
    }

    /// A connection, which the test can hold or lose.
    fn relayed(&self, mut connection: TcpStream) -> DuplexStream {
        let (near, mut far) = duplex(64 * 1024);
        let mut drops = self.state().drops.subscribe();
        let mut held = self.state().held.subscribe();
        tokio::spawn(async move {
            let _ = held.wait_for(|held| !held).await;
            drops.mark_unchanged();
            tokio::select! {
                _ = copy_bidirectional(&mut connection, &mut far) => return,
                _ = drops.changed() => return,
                _ = held.wait_for(|held| *held) => {}
            }
            let _ = held.wait_for(|held| !held).await;
        });
        near
    }

    /// Gives an agent a session's first connection, or a further one.
    fn connected(&self, server: &Arc<Server>, session: String, socket: WebSocket) {
        let mut state = self.state();
        if state.unserved {
            tokio::spawn(async move {
                let _socket = socket;
                std::future::pending::<()>().await;
            });
            return;
        }
        if let Some(served) = state.served.get(&session) {
            let _ = served.connections.send(socket);
            return;
        }
        if state.over.contains(&session) {
            return;
        }
        let (connections, next) = mpsc::unbounded_channel();
        connections.send(socket).unwrap_or_else(|_| unreachable!());
        let next = Arc::new(AsyncMutex::new(next));
        let broker = self.clone();
        let open = move |_| {
            let (next, broker) = (next.clone(), broker.clone());
            async move {
                let socket = next.lock().await.recv().await;
                let gone = zae_tunnel_agent::Error::Unreachable("it is over".into());
                let socket = socket.ok_or(gone)?;
                let lost = {
                    let mut state = broker.state();
                    if state.channels_fail > 0 {
                        state.channels_fail -= 1;
                        let failed = zae_tunnel_agent::Error::Unreachable("it failed".into());
                        return Err(failed);
                    }
                    let lost = state.channels_lost > 0;
                    if lost {
                        state.channels_lost -= 1;
                        state.drops.send_modify(|drops| *drops += 1);
                    }
                    lost
                };
                if lost {
                    // Its connection is gone before the agent sends anything on it.
                    sleep(Duration::from_millis(50)).await;
                }
                Ok((socket, "the-agents-token".to_owned()))
            }
        };
        let (tell, told) = oneshot::channel();
        let served = Served {
            connections,
            _over: tell,
        };
        state.served.insert(session.clone(), served);
        let started = Started {
            session_id: session.clone(),
            properties: state.properties.clone(),
        };
        let (broker, server) = (self.clone(), server.clone());
        tokio::spawn(async move {
            let over = async {
                let _ = told.await;
            };
            let _ = server.serve(started, open, over).await;
            // The agent's last message has it over, and AWS keeps it `Terminating` until the
            // broker ends it (`docs/research/2026-12-04-aws-session-behaviour.md`, fact 2).
            broker.state().end(&session);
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

/// Who asks, if their token holds.
fn person(headers: &HeaderMap) -> Option<&str> {
    let bearer = headers["authorization"].to_str().unwrap();
    match bearer.rsplit_once('.') {
        None if bearer == "Bearer the-access-token" => Some("owner-1"),
        Some((_, person)) if person != "nobody" => Some(person),
        _ => None,
    }
}

/// The one tunnel, of whoever asks.
async fn tunnels(State(broker): State<Broker>, headers: HeaderMap) -> Response {
    if person(&headers).is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let state = broker.state();
    let (services, asked) = (state.listed.clone(), json!(state.owner_asked));
    let home = json!({"id": "tunnel-1", "name": "home", "services": services, "asked": asked});
    json!({"tunnels": [home]}).to_string().into_response()
}

/// Who asks, and what, or what they are answered in place of what they should be.
fn asked(
    state: &mut Inner,
    path: &'static str,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<(String, Value), Response> {
    let Some(person) = person(headers) else {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    };
    let asked: Value = serde_json::from_slice(body).unwrap();
    match path {
        "/sessions" => &mut state.asked,
        "/grants" => &mut state.further,
        "/resume" => &mut state.resumed,
        "/terminate" => &mut state.terminated,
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

/// A change that the owner asks of the tunnel's services, which the stand-in hands to the
/// device's agent at once, as a broker does in the answer to the agent's next report.
async fn ask(State(broker): State<Broker>, headers: HeaderMap, body: Bytes) -> Response {
    if person(&headers).is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let request: ServiceRequest = serde_json::from_slice(&body).unwrap();
    if request.tunnel.as_str() != "home" {
        let refusal = json!({"error": "no_such_tunnel", "message": "you have no such tunnel"});
        return (StatusCode::NOT_FOUND, refusal.to_string()).into_response();
    }
    let mut state = broker.state();
    let mut asked = Asked {
        id: format!("asked-{}", state.owner_asked.len() + 1),
        change: request.change,
        plain_access: request.plain_access,
        answer: None,
    };
    let answer = json!(AskedOf {
        tunnel: request.tunnel,
        asked: asked.clone(),
    });
    if !state.offline {
        let (list, services) = state.device.clone().unwrap();
        asked.answer = zae_tunnel_agent::answer(&list, &asked);
        let now = list.read().unwrap();
        state.listed = json!(now);
        services.send_replace(Some(now));
    }
    state.owner_asked.push(asked);
    (StatusCode::ACCEPTED, answer.to_string()).into_response()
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
    let (owner, client_key, protocol) = &state.clients[asked["session"].as_str().unwrap()];
    if *owner != person {
        let refusal = json!({"error": "no_such_session", "message": "why"});
        return (StatusCode::NOT_FOUND, refusal.to_string()).into_response();
    }
    let (client_key, protocol) = (*client_key, protocol.clone());
    if state.gives_no_more {
        let refusal = json!({"error": "no_such_service", "message": "why"});
        return (StatusCode::NOT_FOUND, refusal.to_string()).into_response();
    }
    let grant = state.grant(asked["service"].as_str().unwrap(), client_key, &protocol);
    (StatusCode::CREATED, json!({"grant": grant}).to_string()).into_response()
}

/// The session that a call is about, if it is the caller's and not yet forgotten. It may be
/// over, as AWS keeps one `Terminating` that its agent ended.
fn known(
    state: &mut Inner,
    path: &'static str,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<String, Response> {
    let (person, asked) = asked(state, path, headers, body)?;
    let session = asked["session"].as_str().unwrap();
    let owner = state.clients.get(session).map(|(owner, ..)| owner);
    let forgotten = state.ended.iter().any(|ended| ended == session);
    if owner == Some(&person) && !forgotten {
        return Ok(session.to_owned());
    }
    Err(no_such_session())
}

fn no_such_session() -> Response {
    let refusal = json!({"error": "no_such_session", "message": "why"});
    (StatusCode::NOT_FOUND, refusal.to_string()).into_response()
}

async fn resume(State(broker): State<Broker>, headers: HeaderMap, body: Bytes) -> Response {
    let mut state = broker.state();
    match known(&mut state, "/resume", &headers, &body) {
        // The broker ends one that is over as it says that it does not have it, and the
        // client, told so, asks for no end (`Carried` in
        // `crates/zae-tunnel-client/src/session.rs`). A client that closes its session asks
        // to resume it when its connection is lost before it hears that the agent ended it.
        Ok(session) if state.over.contains(&session) => {
            state.forget(session);
            no_such_session()
        }
        Ok(session) => {
            let stream_url = state.stream(&session);
            let token = format!("a-further-token-of-{session}");
            json!({"stream_url": stream_url, "token": token})
                .to_string()
                .into_response()
        }
        Err(refusal) => refusal,
    }
}

async fn terminate(State(broker): State<Broker>, headers: HeaderMap, body: Bytes) -> Response {
    let mut state = broker.state();
    match known(&mut state, "/terminate", &headers, &body) {
        // One that is over is ended too, as AWS ends one that stays `Terminating`
        // (`docs/research/2026-12-04-aws-session-behaviour.md`, fact 2).
        Ok(session) => {
            state.forget(session.clone());
            json!({"session": session}).to_string().into_response()
        }
        Err(refusal) => refusal,
    }
}

async fn session(State(broker): State<Broker>, headers: HeaderMap, body: Bytes) -> Response {
    let mut state = broker.state();
    let (person, asked) = match asked(&mut state, "/sessions", &headers, &body) {
        Ok(asked) => asked,
        Err(refusal) => return refusal,
    };
    let client_key = serde_json::from_value(asked["client_key"].clone()).unwrap();
    // The first that the tunnel accepts of those that the client offers: the agent's order
    // decides, as the broker's does.
    let offered: Vec<Protocol> = match &state.offers {
        Some(offers) => offers.clone(),
        None => serde_json::from_value(asked["protocols"].clone()).unwrap(),
    };
    let shared = state.reported.iter().find(|it| offered.contains(it));
    let Some(protocol) = state.grants_protocol.clone().or(shared.cloned()) else {
        // The broker's own words (`crates/zae-tunnel-broker/src/answer.rs`).
        let message = "the client and the agent of your tunnel home have no protocol in \
                       common: update the older one";
        let refusal = json!({"error": "protocol_unsupported", "message": message});
        return (StatusCode::CONFLICT, refusal.to_string()).into_response();
    };
    state.granted.push(protocol.clone());
    let grant = state.grant(asked["service"].as_str().unwrap(), client_key, &protocol);
    let session = format!("session-{}", state.asked.len());
    let client = (person, client_key, protocol);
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

/// A session that is over, as AWS keeps one `Terminating` that its agent ended, is ended at
/// its client's next call about it, and once
/// (`docs/research/2026-12-04-aws-session-behaviour.md`, fact 2).
#[tokio::test]
async fn a_session_that_is_over_is_ended_once_at_its_clients_next_call() {
    let ends = Ends::start().await;
    let http = zae_tunnel_native::Http::new("test").unwrap();
    let call = async |path: &str, body: Value| {
        let url = format!("{}{path}", ends.client.broker());
        let request = axum::http::Request::post(url)
            .header("authorization", "Bearer the-access-token")
            .body(body.to_string().into_bytes())
            .unwrap();
        http.exchange(request).await.unwrap().status().as_u16()
    };
    let key = SecretKey::new(KEY).public();
    for _ in 0..2 {
        let protocols = Encryption::Any.protocols();
        let asked = json!({"service": "echo", "client_key": key, "protocols": protocols});
        assert_eq!(call("/sessions", asked).await, 201);
    }
    let (one, two) = (
        json!({"session": "session-1"}),
        json!({"session": "session-2"}),
    );
    ends.state()
        .over
        .extend(["session-1".into(), "session-2".into()]);

    let first = [
        call("/terminate", one.clone()).await,
        call("/resume", two.clone()).await,
    ];
    let again = [
        call("/terminate", one.clone()).await,
        call("/resume", one).await,
        call("/terminate", two.clone()).await,
        call("/resume", two).await,
    ];

    assert_eq!(first, [200, 404]);
    assert_eq!(again, [404; 4]);
    assert_eq!(ends.state().ended, ["session-1", "session-2"]);
}

/// The least time that so many bytes take under a cap of so many a second. What goes out
/// at once is the cap's allowance and the one message, of `1 / TURNS` of the cap, that a
/// session sends before it waits (`crates/zae-tunnel-core/src/session/pace.rs`): of
/// 300,000 bytes at 200,000 a second, 30,000 go at once and the rest take 1.35 s.
#[allow(
    dead_code,
    reason = "the program's and the agent's tests use it, not the joined ones"
)]
pub fn least_at_the_cap(bytes: u64, cap: u64) -> Duration {
    use zae_tunnel_core::session::{ALLOWANCE, TURNS};
    let at_once = cap * ALLOWANCE / 1000 + cap / TURNS;
    Duration::from_millis((bytes - at_once) * 1000 / cap)
}
