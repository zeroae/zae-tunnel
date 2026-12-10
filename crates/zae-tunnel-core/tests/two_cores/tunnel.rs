//! Two cores with the tunnel layer, joined in memory, and a broker that signs
//! grants with a key of the test's own.

use std::{
    collections::{BTreeMap, BTreeSet},
    mem,
};

use bytes::Bytes;
use data_encoding::BASE64URL_NOPAD;
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use serde_json::{Value, json};
use zae_tunnel_core::{
    UnixMillis,
    grant::{self, Grant, Keys, Protocol, PublicKey},
    session::{self, Frame},
    tunnel::{
        CallError, Event, Input, Output, PROTOCOLS, Read, Role, SecretKey, Settings, StreamId,
        Tunnel,
    },
    yamux::{Limits, Multiplexer},
};

use super::{End, Random, random, stream, time};

/// The tunnel the agent's core serves.
pub const TUNNEL: &str = "tunnel-1";

/// When a grant ends, in seconds: an hour from the time the cores start at.
pub const EXPIRES: u64 = START / 1000 + 60 * 60;

pub const START: u64 = 1_764_633_600_000;

/// How much of a stream the tunnel layer lets be on its way, or unread, at each end,
/// once the stream is read.
pub const STREAM_WINDOW: usize = 2 << 20;

/// The window of a stream that was never read: yamux's first, at both ends.
pub const FIRST_WINDOW: usize = 256 * 1024;

/// The most that an end holds unread of all the streams of its session at once.
pub const SESSION_BUDGET: usize = 72 << 20;

/// How many streams the client may have open at once, its reserved stream among them.
pub const STREAMS: usize = 256;

/// A key that signs grants.
pub struct Broker {
    id: &'static str,
    key: SigningKey,
}

impl Broker {
    pub fn new(id: &'static str, seed: u8) -> Broker {
        let key = SigningKey::from_slice(&[seed; 32]).unwrap();
        Broker { id, key }
    }

    /// The key set the broker serves.
    pub fn keys(&self) -> Keys {
        let json = json!({ "keys": [self.jwk()] }).to_string();
        Keys::read(json.as_bytes()).unwrap()
    }

    pub fn jwk(&self) -> Value {
        let point = self.key.verifying_key().to_sec1_point(false);
        json!({
            "kty": "EC",
            "crv": "P-256",
            "kid": self.id,
            "x": BASE64URL_NOPAD.encode(point.x().unwrap()),
            "y": BASE64URL_NOPAD.encode(point.y().unwrap()),
        })
    }

    pub fn sign(&self, grant: &Grant) -> String {
        let input = grant.signing_input(self.id);
        let signature: Signature = self.key.sign(input.as_bytes());
        grant::signed(&input, &signature.to_bytes().into())
    }
}

/// The broker whose key the agent's core is given.
pub fn broker() -> Broker {
    Broker::new("key-1", 1)
}

/// The grant the broker gives a client that made this key.
pub fn grant(client_key: PublicKey) -> Grant {
    Grant {
        tunnel: TUNNEL.into(),
        service: "web".into(),
        owner: "owner-1".into(),
        client_key,
        protocol: Protocol::NoiseIk,
        expires: EXPIRES,
    }
}

pub fn client_role() -> Role {
    let version = "1.2.896.0".into();
    Role::Client { version }
}

/// The key pair the tunnel got when it was registered.
pub fn tunnel_key() -> SecretKey {
    SecretKey::new([9; 32])
}

pub fn agent_role() -> Role {
    agent_accepting(&PROTOCOLS)
}

/// An agent's role, whose tunnel accepts these encryption protocols, in this order.
pub fn agent_accepting(protocols: &[Protocol]) -> Role {
    let super::Role::Agent {
        version,
        instance_id,
        session_id,
        properties,
    } = super::agent_role()
    else {
        unreachable!()
    };
    Role::Agent {
        version,
        instance_id,
        session_id,
        properties,
        tunnel: TUNNEL.into(),
        key: tunnel_key(),
        grant_keys: broker().keys(),
        services: services(&["web", "db"]),
        protocols: protocols.to_vec(),
    }
}

pub fn services(names: &[&str]) -> BTreeSet<String> {
    names.iter().copied().map(String::from).collect()
}

/// A core and what came out of it.
pub struct Core {
    pub tunnel: Tunnel<Random>,
    /// The messages it sent and that were not moved yet.
    pub outgoing: Vec<Bytes>,
    /// Its events, but for those that say a stream can be read.
    pub events: Vec<Event>,
    /// What it read of each stream.
    pub read: BTreeMap<StreamId, Vec<u8>>,
    /// The streams it read to their end.
    pub ended: BTreeSet<StreamId>,
    /// The streams that it does not read.
    pub held: BTreeSet<StreamId>,
    /// The time at which it wants to be called.
    pub next_call: Option<u64>,
}

impl Core {
    pub fn new(role: Role, settings: Settings, random: Random) -> Core {
        Core::of(Tunnel::new(role, settings, random))
    }

    pub fn of(tunnel: Tunnel<Random>) -> Core {
        Core {
            tunnel,
            outgoing: Vec::new(),
            events: Vec::new(),
            read: BTreeMap::new(),
            ended: BTreeSet::new(),
            held: BTreeSet::new(),
            next_call: None,
        }
    }

    /// All that it read, of any stream.
    pub fn bytes(&self) -> Vec<u8> {
        self.read.values().flatten().copied().collect()
    }

    /// Gives a core some input, and takes all that comes out.
    pub fn handle(&mut self, now: u64, input: Input<'_>) {
        self.tunnel.handle(time(now), input);
        self.poll(now);
    }

    pub fn open(&mut self, now: u64, service: &str) -> Result<StreamId, CallError> {
        let stream = self.tunnel.open(time(now), service);
        self.poll(now);
        stream
    }

    pub fn further_grant(&mut self, now: u64, grant: &str) -> Result<(), CallError> {
        let sent = self.tunnel.further_grant(time(now), grant);
        self.poll(now);
        sent
    }

    pub fn write(&mut self, now: u64, stream: StreamId, bytes: &[u8]) -> Result<usize, CallError> {
        let count = self.tunnel.write(time(now), stream, bytes);
        self.poll(now);
        count
    }

    pub fn finish(&mut self, now: u64, stream: StreamId) -> Result<(), CallError> {
        let finished = self.tunnel.finish(time(now), stream);
        self.poll(now);
        finished
    }

    pub fn reset(&mut self, now: u64, stream: StreamId) {
        self.tunnel.reset(time(now), stream);
        self.poll(now);
    }

    pub fn close(&mut self, now: u64) {
        self.tunnel.close(time(now));
        self.poll(now);
    }

    /// Reads what there is of a stream.
    pub fn read(&mut self, now: u64, stream: StreamId) {
        let mut buffer = [0; 4096];
        for _ in 0..1_000_000 {
            match self.tunnel.read(time(now), stream, &mut buffer) {
                Ok(Read::Bytes(count)) => {
                    let read = self.read.entry(stream).or_default();
                    read.extend_from_slice(&buffer[..count]);
                }
                Ok(Read::Ended) => {
                    self.ended.insert(stream);
                    return;
                }
                Ok(Read::Waiting) | Err(_) => return,
            }
        }
        panic!("more and more can be read");
    }

    /// Takes all that comes out.
    pub fn poll(&mut self, now: u64) {
        for _ in 0..1_000_000 {
            match self.tunnel.poll(time(now)) {
                Output::Send(Frame::Text(_)) => {}
                Output::Send(Frame::Binary(message)) => self.outgoing.push(message),
                Output::Event(Event::Readable(stream)) => {
                    if !self.held.contains(&stream) {
                        self.read(now, stream);
                    }
                }
                Output::Event(event) => self.events.push(event),
                Output::Wait(next_call) => {
                    self.next_call = next_call.map(UnixMillis::get);
                    return;
                }
            }
        }
        panic!("it never waits");
    }
}

pub struct TwoTunnels {
    pub client: Core,
    pub agent: Core,
    pub now: u64,
    /// Every message an end sent, with the end.
    pub sent: Vec<(End, Bytes)>,
    /// A stream for tests that need one, and no more than one.
    stream: Option<StreamId>,
}

impl TwoTunnels {
    pub fn new(settings: Settings) -> TwoTunnels {
        TwoTunnels::of(
            Core::new(client_role(), settings.clone(), random(1)),
            Core::new(agent_role(), settings, random(2)),
        )
    }

    pub fn of(client: Core, agent: Core) -> TwoTunnels {
        TwoTunnels {
            client,
            agent,
            now: START,
            sent: Vec::new(),
            stream: None,
        }
    }

    /// Two cores whose channel is open.
    pub fn open(settings: Settings) -> TwoTunnels {
        TwoTunnels::open_until(EXPIRES, settings)
    }

    /// The same, with a grant that ends then.
    pub fn open_until(expires: u64, settings: Settings) -> TwoTunnels {
        let mut cores = TwoTunnels::new(settings);
        let grant = Grant {
            expires,
            ..grant(cores.client.tunnel.client_key().unwrap())
        };
        cores.grant_with(&broker().sign(&grant));
        cores.connect();
        cores.run();
        for core in [&mut cores.client, &mut cores.agent] {
            assert!(
                matches!(core.events[..], [Event::Open { .. }]),
                "{:?}",
                core.events,
            );
            core.events.clear();
        }
        cores
    }

    /// The client gets a grant from the broker, for this encryption protocol.
    pub fn grant_of(&mut self, protocol: Protocol) -> String {
        let client_key = self.client.tunnel.client_key().unwrap();
        let grant = broker().sign(&Grant {
            protocol,
            ..grant(client_key)
        });
        self.grant_with(&grant);
        grant
    }

    /// The client gets a grant from the broker.
    pub fn grant(&mut self) {
        let grant = grant(self.client.tunnel.client_key().unwrap());
        self.grant_with(&broker().sign(&grant));
    }

    /// The client gets a grant from its driver.
    pub fn grant_with(&mut self, grant: &str) {
        let tunnel_key = tunnel_key().public();
        let input = Input::Grant { grant, tunnel_key };
        self.client.handle(self.now, input);
    }

    /// The agent's driver gives it the keys of a broker.
    pub fn grant_keys(&mut self, keys: Keys) {
        self.agent.handle(self.now, Input::GrantKeys(keys));
    }

    /// The client gets a further grant from its driver.
    pub fn further_grant(&mut self, grant: &str) -> Result<(), CallError> {
        self.client.further_grant(self.now, grant)
    }

    /// What a grant for a service says that the broker gives this client.
    pub fn grant_for(&self, service: &str) -> Grant {
        let service = service.into();
        Grant {
            service,
            ..grant(self.client.tunnel.client_key().unwrap())
        }
    }

    /// The services the agent's tunnel has now.
    pub fn services(&mut self, names: &[&str]) {
        let input = Input::Services(services(names));
        self.agent.handle(self.now, input);
    }

    /// Both WebSockets open.
    pub fn connect(&mut self) {
        let token = "token";
        self.agent.handle(self.now, Input::Connected { token });
        self.client.handle(self.now, Input::Connected { token });
    }

    pub fn core(&mut self, end: End) -> &mut Core {
        match end {
            End::Client => &mut self.client,
            End::Agent => &mut self.agent,
        }
    }

    /// Writes to the one stream, which is opened when it is first needed, and says
    /// how many of the bytes were taken.
    pub fn write(&mut self, end: End, bytes: &[u8]) -> usize {
        if self.stream.is_none() {
            self.stream = self.client.open(self.now, "web").ok();
            self.run();
        }
        let (now, Some(stream)) = (self.now, self.stream) else {
            return 0;
        };
        let count = self.core(end).write(now, stream, bytes);
        count.unwrap_or_default()
    }

    /// Writes to the one stream and moves messages, until all is written.
    pub fn write_all(&mut self, end: End, mut bytes: &[u8]) {
        for _ in 0..1_000_000 {
            if bytes.is_empty() {
                return;
            }
            bytes = &bytes[self.write(end, bytes)..];
            self.run();
        }
        panic!("it takes no more");
    }

    /// Writes to a stream what it has to have room for.
    #[track_caller]
    pub fn write_to(&mut self, end: End, stream: StreamId, bytes: &[u8]) {
        let now = self.now;
        let count = self.core(end).write(now, stream, bytes);
        assert_eq!(count, Ok(bytes.len()));
    }

    #[track_caller]
    pub fn finish(&mut self, end: End, stream: StreamId) {
        let now = self.now;
        assert_eq!(self.core(end).finish(now, stream), Ok(()));
    }

    /// Whether some bytes appear in what the session layer carried.
    pub fn appears(&self, bytes: &[u8]) -> bool {
        let sent = self.sent.iter().map(|(_, message)| message.clone());
        let carried: Vec<u8> = stream(&sent.collect::<Vec<_>>())
            .into_iter()
            .flat_map(|it| it.payload)
            .collect();
        carried.windows(bytes.len()).any(|window| window == bytes)
    }

    /// Moves messages until neither core sends more.
    pub fn run(&mut self) {
        self.run_over(|_, messages| messages);
    }

    /// Moves messages over a link, which says what arrives of the messages an
    /// end sent, until neither core sends more.
    pub fn run_over(&mut self, mut link: impl FnMut(End, Vec<Bytes>) -> Vec<Bytes>) {
        for _ in 0..10_000 {
            if !(self.turn(End::Agent, &mut link) | self.turn(End::Client, &mut link)) {
                return;
            }
        }
        panic!("the cores never stop");
    }

    fn turn(&mut self, from: End, link: &mut impl FnMut(End, Vec<Bytes>) -> Vec<Bytes>) -> bool {
        let sent = mem::take(&mut self.core(from).outgoing);
        if sent.is_empty() {
            return false;
        }
        self.sent.extend(sent.iter().map(|it| (from, it.clone())));
        let now = self.now;
        let to = match from {
            End::Client => End::Agent,
            End::Agent => End::Client,
        };
        for message in link(from, sent) {
            self.core(to).handle(now, Input::Message(message));
        }
        true
    }
}

/// A client that speaks the session layer alone, so a test writes what it likes
/// to an agent's core.
pub struct RawClient {
    pub client: super::Core,
    pub agent: Core,
    pub now: u64,
    /// Every message the agent sent.
    pub sent: Vec<Bytes>,
}

impl RawClient {
    /// A client whose session is open.
    pub fn open() -> RawClient {
        let settings = Settings::default();
        let session = settings.session.clone();
        let mut raw = RawClient {
            client: super::Core::new(super::client_role(), session, random(3)),
            agent: Core::new(agent_role(), settings, random(4)),
            now: START,
            sent: Vec::new(),
        };
        let token = "token";
        raw.agent.handle(raw.now, Input::Connected { token });
        let connected = session::Input::Connected { token };
        raw.client.handle(raw.now, connected);
        raw.run();
        raw
    }

    pub fn write(&mut self, bytes: &[u8]) {
        let write = session::Input::Write(bytes);
        assert_eq!(self.client.handle(self.now, write), bytes.len());
        self.run();
    }

    /// Moves messages until neither core sends more.
    pub fn run(&mut self) {
        for _ in 0..1_000_000 {
            let from_agent = mem::take(&mut self.agent.outgoing);
            let from_client = mem::take(&mut self.client.outgoing);
            if from_agent.is_empty() && from_client.is_empty() {
                return;
            }
            self.sent.extend(from_agent.iter().cloned());
            for message in from_agent {
                let input = session::Input::Message(message);
                self.client.handle(self.now, input);
            }
            for message in from_client {
                self.agent.handle(self.now, Input::Message(message));
            }
        }
        panic!("the cores never stop");
    }
}

/// The private half of a client's key, for a first message that snow makes.
pub const RAW_KEY: [u8; 32] = [5; 32];

/// A client's first message to a tunnel, as snow makes it, and the handshake.
pub fn first_message(tunnel: PublicKey, payload: &[u8]) -> (Vec<u8>, snow::HandshakeState) {
    let mut handshake = builder()
        .local_private_key(&RAW_KEY)
        .unwrap()
        .remote_public_key(&tunnel.0)
        .unwrap()
        .build_initiator()
        .unwrap();
    let mut message = [0; 65_535];
    let count = handshake.write_message(payload, &mut message).unwrap();
    (framed(&message[..count]), handshake)
}

/// A message of the channel's, with its length before it.
pub fn framed(message: &[u8]) -> Vec<u8> {
    let length = u16::try_from(message.len()).unwrap();
    [&length.to_be_bytes()[..], message].concat()
}

/// snow asks for a source of randomness even when its one key is fixed.
struct NoRandom;

impl snow::types::Random for NoRandom {
    fn try_fill_bytes(&mut self, _: &mut [u8]) -> Result<(), snow::Error> {
        Err(snow::Error::Rng)
    }
}

impl snow::resolvers::CryptoResolver for NoRandom {
    fn resolve_rng(&self) -> Option<Box<dyn snow::types::Random>> {
        Some(Box::new(NoRandom))
    }

    fn resolve_dh(&self, _: &snow::params::DHChoice) -> Option<Box<dyn snow::types::Dh>> {
        None
    }

    fn resolve_hash(&self, _: &snow::params::HashChoice) -> Option<Box<dyn snow::types::Hash>> {
        None
    }

    fn resolve_cipher(
        &self,
        _: &snow::params::CipherChoice,
    ) -> Option<Box<dyn snow::types::Cipher>> {
        None
    }
}

/// One end of a channel that speaks it by hand, and a core at the other end, so a
/// test puts what it likes into the channel.
pub struct RawChannel {
    pub session: super::Core,
    pub core: Core,
    pub now: u64,
    noise: snow::TransportState,
    /// The streams, for a test that sends whole frames.
    pub mux: Multiplexer,
}

impl RawChannel {
    /// A client, with a grant of its driver's. Nothing is sent but the handshake.
    pub fn client(grant: &str) -> RawChannel {
        let core = Core::new(agent_role(), Settings::default(), random(4));
        RawChannel::client_of(core, grant)
    }

    pub fn client_of(core: Core, grant: &str) -> RawChannel {
        let session = Settings::default().session;
        let session = super::Core::new(super::client_role(), session, random(3));
        let (first, mut handshake) = first_message(tunnel_key().public(), grant.as_bytes());
        let (mut session, mut core, now) = (session, core, START);
        connect(&mut session, &mut core, now);
        session.handle(now, session::Input::Write(&first));
        exchange(&mut session, &mut core, now);
        let mut payload = [0; 100];
        let answer = &session.bytes[2..];
        assert_eq!(handshake.read_message(answer, &mut payload), Ok(0));
        let noise = handshake.into_transport_mode().unwrap();
        session.bytes.clear();
        let mut raw = RawChannel {
            session,
            core,
            now,
            noise,
            mux: Multiplexer::client(Limits::default()),
        };
        raw.put(&[]);
        raw
    }

    /// An agent. Nothing is sent but the handshake.
    pub fn agent() -> RawChannel {
        let mut core = Core::new(client_role(), Settings::default(), random(1));
        let session = Settings::default().session;
        let mut session = super::Core::new(super::agent_role(), session, random(3));
        let now = START;
        let grant = &broker().sign(&grant(core.tunnel.client_key().unwrap()));
        let tunnel_key = tunnel_key().public();
        core.handle(now, Input::Grant { grant, tunnel_key });
        connect(&mut session, &mut core, now);

        let mut handshake = builder()
            .local_private_key(&[9; 32])
            .unwrap()
            .build_responder()
            .unwrap();
        let mut buffer = [0; 65_535];
        let first = &session.bytes[2..];
        handshake.read_message(first, &mut buffer).unwrap();
        session.bytes.clear();
        let count = handshake.write_message(&[], &mut buffer).unwrap();
        let answer = framed(&buffer[..count]);
        session.handle(now, session::Input::Write(&answer));
        exchange(&mut session, &mut core, now);
        RawChannel {
            session,
            core,
            now,
            noise: handshake.into_transport_mode().unwrap(),
            mux: Multiplexer::server(Limits::default()),
        }
    }

    /// Encrypts bytes and puts them into the channel.
    pub fn put(&mut self, bytes: &[u8]) {
        let framed = self.seal(bytes);
        let write = session::Input::Write(&framed);
        let taken = self.session.handle(self.now, write);
        assert_eq!(taken, framed.len());
        self.exchange();
    }

    /// Encrypts bytes as the next message of the channel.
    pub fn seal(&mut self, bytes: &[u8]) -> Vec<u8> {
        let mut message = [0; 65_535];
        let count = self.noise.write_message(bytes, &mut message).unwrap();
        framed(&message[..count])
    }

    /// Moves messages until neither end sends more.
    pub fn exchange(&mut self) {
        exchange(&mut self.session, &mut self.core, self.now);
    }

    /// What came out of the channel since it was last asked for.
    pub fn take(&mut self) -> Vec<u8> {
        self.exchange();
        let mut taken = Vec::new();
        let mut plain = [0; 65_535];
        while let Some(&length) = self.session.bytes.first_chunk() {
            let end = 2 + usize::from(u16::from_be_bytes(length));
            let message = &self.session.bytes[2..end];
            let count = self.noise.read_message(message, &mut plain).unwrap();
            taken.extend_from_slice(&plain[..count]);
            self.session.bytes.drain(..end);
        }
        taken
    }

    /// Moves what the streams hold, until they hold no more.
    pub fn run(&mut self) {
        for _ in 0..100_000 {
            let mut buffer = [0; 16 * 1024];
            let count = self.mux.transmit(&mut buffer);
            if count > 0 {
                self.put(&buffer[..count]);
            }
            let taken = self.take();
            self.mux.receive(&taken);
            if count == 0 && taken.is_empty() {
                return;
            }
        }
        panic!("the ends never stop");
    }

    /// Writes to a stream, and moves it.
    #[track_caller]
    pub fn write(&mut self, stream: StreamId, bytes: &[u8]) {
        assert_eq!(self.mux.write(stream, bytes), Ok(bytes.len()));
        self.run();
    }

    /// What came in of a stream.
    pub fn read(&mut self, stream: StreamId) -> Vec<u8> {
        let (mut read, mut buffer) = (Vec::new(), [0; 4096]);
        while let Ok(Read::Bytes(count)) = self.mux.read(stream, &mut buffer) {
            read.extend_from_slice(&buffer[..count]);
        }
        read
    }
}

fn connect(session: &mut super::Core, core: &mut Core, now: u64) {
    let token = "token";
    core.handle(now, Input::Connected { token });
    session.handle(now, session::Input::Connected { token });
    exchange(session, core, now);
}

fn exchange(session: &mut super::Core, core: &mut Core, now: u64) {
    for _ in 0..100_000 {
        let from_core = mem::take(&mut core.outgoing);
        let from_session = mem::take(&mut session.outgoing);
        if from_core.is_empty() && from_session.is_empty() {
            return;
        }
        for message in from_core {
            session.handle(now, session::Input::Message(message));
        }
        for message in from_session {
            core.handle(now, Input::Message(message));
        }
    }
    panic!("the ends never stop");
}

/// What snow makes one end of a handshake with.
fn builder() -> snow::Builder<'static> {
    let pattern = "Noise_IK_25519_ChaChaPoly_SHA256".parse().unwrap();
    let resolver = Box::new(snow::resolvers::DefaultResolver);
    let resolver = snow::resolvers::FallbackResolver::new(resolver, Box::new(NoRandom));
    snow::Builder::with_resolver(pattern, Box::new(resolver))
        .fixed_ephemeral_key_for_testing_only(&[6; 32])
}

/// The grant of the client whose key is the test's, as the broker gives it.
pub fn raw_grant() -> Grant {
    grant(SecretKey::new(RAW_KEY).public())
}
