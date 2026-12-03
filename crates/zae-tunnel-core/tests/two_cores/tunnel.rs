//! Two cores with the tunnel layer, joined in memory, and a broker that signs
//! grants with a key of the test's own.

use std::mem;

use bytes::Bytes;
use data_encoding::BASE64URL_NOPAD;
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use serde_json::{Value, json};
use zae_tunnel_core::{
    UnixMillis,
    grant::{self, Grant, Keys, Protocol, PublicKey},
    session::{self, Frame},
    tunnel::{Event, Input, Output, Role, SecretKey, Settings, Tunnel},
};

use super::{End, Random, random, time};

/// The tunnel the agent's core serves.
pub const TUNNEL: &str = "tunnel-1";

/// When a grant ends, in seconds: an hour from the time the cores start at.
pub const EXPIRES: u64 = START / 1000 + 60 * 60;

pub const START: u64 = 1_764_633_600_000;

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
        mapping: "web".into(),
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
    }
}

/// A core and what came out of it.
pub struct Core {
    pub tunnel: Tunnel<Random>,
    /// The messages it sent and that were not moved yet.
    pub outgoing: Vec<Bytes>,
    /// Its events, but for the bytes.
    pub events: Vec<Event>,
    /// The bytes it got from the other end.
    pub bytes: Vec<u8>,
    /// The time at which it wants to be called.
    pub next_call: Option<u64>,
}

impl Core {
    pub fn new(role: Role, settings: Settings, random: Random) -> Core {
        Core {
            tunnel: Tunnel::new(role, settings, random),
            outgoing: Vec::new(),
            events: Vec::new(),
            bytes: Vec::new(),
            next_call: None,
        }
    }

    /// Gives a core some input, and takes all that comes out.
    pub fn handle(&mut self, now: u64, input: Input<'_>) -> usize {
        let count = self.tunnel.handle(time(now), input);
        self.poll(now);
        count
    }

    /// Takes all that comes out.
    pub fn poll(&mut self, now: u64) {
        for _ in 0..1_000_000 {
            match self.tunnel.poll(time(now)) {
                Output::Send(Frame::Text(_)) => {}
                Output::Send(Frame::Binary(message)) => self.outgoing.push(message),
                Output::Event(Event::Bytes(bytes)) => self.bytes.extend_from_slice(&bytes),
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
}

impl TwoTunnels {
    pub fn new(settings: Settings) -> TwoTunnels {
        TwoTunnels {
            client: Core::new(client_role(), settings.clone(), random(1)),
            agent: Core::new(agent_role(), settings, random(2)),
            now: START,
            sent: Vec::new(),
        }
    }

    /// Two cores whose channel is open.
    pub fn open(settings: Settings) -> TwoTunnels {
        let mut cores = TwoTunnels::new(settings);
        cores.grant();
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

    pub fn write(&mut self, end: End, bytes: &[u8]) -> usize {
        let now = self.now;
        self.core(end).handle(now, Input::Write(bytes))
    }

    /// Moves messages until neither core sends more.
    pub fn run(&mut self) {
        self.run_over(|_, messages| messages);
    }

    /// Moves messages over a link, which says what arrives of the messages an
    /// end sent, until neither core sends more.
    pub fn run_over(&mut self, mut link: impl FnMut(End, Vec<Bytes>) -> Vec<Bytes>) {
        for _ in 0..1_000_000 {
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
    let pattern = "Noise_IK_25519_ChaChaPoly_SHA256".parse().unwrap();
    let resolver = Box::new(snow::resolvers::DefaultResolver);
    let resolver = snow::resolvers::FallbackResolver::new(resolver, Box::new(NoRandom));
    let mut handshake = snow::Builder::with_resolver(pattern, Box::new(resolver))
        .local_private_key(&RAW_KEY)
        .unwrap()
        .remote_public_key(&tunnel.0)
        .unwrap()
        .fixed_ephemeral_key_for_testing_only(&[6; 32])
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
