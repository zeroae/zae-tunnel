//! The tunnel layer: zae-tunnel's own protocol, inside a session, in the client's
//! role and the agent's.
//!
//! A [`Tunnel`] is a [`Session`] whose bytes are encrypted end to end (ADR 0003),
//! and its driver drives it as it does a session. The client's core makes a key;
//! its driver gets a grant that names the key from the broker, and hands it over:
//!
//! ```
//! use zae_tunnel_core::{
//!     UnixMillis,
//!     grant::{Grant, Protocol},
//!     tunnel::{Input, Output, Role, SecretKey, Settings, Tunnel},
//! };
//!
//! # let random = |bytes: &mut [u8]| bytes.fill(4);
//! # let now = UnixMillis::new(1_764_633_600_000).unwrap();
//! # let tunnel_key = SecretKey::new([9; 32]).public();
//! # let broker = |client_key| {
//! #     let grant = Grant {
//! #         tunnel: "tunnel-1".into(),
//! #         mapping: "web".into(),
//! #         owner: "owner-1".into(),
//! #         client_key,
//! #         protocol: Protocol::NoiseIk,
//! #         expires: 1_764_637_200,
//! #     };
//! #     zae_tunnel_core::grant::signed(&grant.signing_input("key-1"), &[0; 64])
//! # };
//! let version = "1.2.896.0".into();
//! let role = Role::Client { version };
//! let mut tunnel = Tunnel::new(role, Settings::default(), random);
//!
//! let grant = &broker(tunnel.client_key().unwrap());
//! tunnel.handle(now, Input::Grant { grant, tunnel_key });
//! tunnel.handle(now, Input::Connected { token: "token" });
//! assert!(matches!(tunnel.poll(now), Output::Send(_)));
//! ```
//!
//! The client's first message carries the grant. The agent's core admits a client
//! whose grant the broker signed, for the tunnel and for the key that the client
//! holds, and that has not expired. It tells a client why it is refused only if
//! the broker vouched for it. To anyone else it says nothing: the driver closes
//! the session when it has [`Event::Ended`], and logs the reason on the box.

mod error;
mod noise;

use std::{
    collections::{BTreeMap, VecDeque},
    mem,
    time::Duration,
};

use bytes::{Buf, Bytes, BytesMut};

use crate::{
    UnixMillis,
    clock::Clock,
    grant::{Fault, Grant, Keys, Protocol, PublicKey, Refusal},
    session::{self, Frame, Session},
};
pub use error::{Error, Stranger};
pub use noise::SecretKey;
use noise::{Channel, Ephemeral, Handshake};

/// What a core supports, in either role.
pub const PROTOCOLS: [Protocol; 1] = [Protocol::NoiseIk];

/// Which end of a session a core is.
#[derive(Clone, Debug)]
pub enum Role {
    Client {
        /// The version it reports, in AWS's numbering.
        version: String,
    },
    Agent {
        /// The version it reports, in AWS's numbering.
        version: String,
        /// The id AWS gave the box.
        instance_id: String,
        session_id: String,
        /// What the session's document says of the port.
        properties: BTreeMap<String, String>,
        /// The tunnel the session is to.
        tunnel: String,
        /// The tunnel's key.
        key: SecretKey,
        /// The keys the broker signs grants with, as far as they are known.
        grant_keys: Keys,
    },
}

/// What a tunnel's session does that its driver may change. There is no setting
/// that sends anything unencrypted.
#[derive(Clone, Debug)]
pub struct Settings {
    pub session: session::Settings,
    /// How long the channel may take to open, from the time the session is open.
    pub handshake_timeout: Duration,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            session: session::Settings::default(),
            handshake_timeout: Duration::from_secs(15),
        }
    }
}

/// What goes in, beside the time.
pub enum Input<'a> {
    /// A WebSocket to the session's stream address is open.
    Connected { token: &'a str },
    /// A message came in over the WebSocket, as text or as binary.
    Message(Bytes),
    /// What the broker gave the client for its key: the grant, and the key of the
    /// tunnel.
    Grant {
        grant: &'a str,
        tunnel_key: PublicKey,
    },
    /// The broker's keys, as its key set has them now.
    GrantKeys(Keys),
    /// Bytes to carry to the other end.
    Write(&'a [u8]),
}

/// What comes out.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Output {
    /// Send this over the WebSocket.
    Send(Frame),
    Event(Event),
    /// Nothing more until there is input, or until this time.
    Wait(Option<UnixMillis>),
}

/// What became of the channel between the two ends.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Event {
    /// The channel is open. It comes once, and first.
    Open {
        /// The version the other end reports, in AWS's numbering.
        peer_version: String,
    },
    /// An agent's core needs the broker's key set as it is now: a client's grant
    /// names a key it does not know. It comes once at most.
    GrantKeysNeeded,
    /// The next bytes the other end wrote.
    Bytes(Bytes),
    /// The channel has ended. Nothing follows.
    Ended(Error),
}

/// One session, encrypted end to end.
pub struct Tunnel<R> {
    session: Session<R>,
    handshake_timeout: Duration,
    clock: Clock,
    phase: Phase,
    /// The client's only.
    client_key: Option<PublicKey>,
    /// The version the other end said it has, once the session is open.
    peer_version: Option<String>,
    /// When the session was open, by the time that has passed.
    began: Option<u64>,
    /// What came in and is not a whole message.
    incoming: BytesMut,
    /// What is encrypted, and the session had no room for. While there is some, no
    /// write is taken.
    unsent: BytesMut,
    events: VecDeque<Event>,
}

/// What an agent's core checks a client's grant against.
struct Agent {
    tunnel: String,
    grant_keys: Keys,
}

/// What an agent's core says to a client that shows a grant.
enum Verdict {
    Admitted,
    Refused(Refusal),
    /// Nothing.
    Stranger(Stranger),
}

enum Phase {
    /// The client's, until the session is open and it has a grant.
    Ready {
        key: SecretKey,
        ephemeral: Ephemeral,
        /// The grant, and the key of the tunnel.
        granted: Option<(String, PublicKey)>,
    },
    /// The client's, until the agent answers.
    Asked(Handshake),
    /// The agent's, until the client's first message.
    Listening {
        handshake: Handshake,
        agent: Agent,
    },
    /// The agent's, until it has the key that the client's grant names.
    Checking {
        handshake: Handshake,
        agent: Agent,
        grant: Vec<u8>,
    },
    /// The agent's, until the client shows that it holds the key its grant names.
    /// Whoever saw a client's first message can play it again, and cannot read the
    /// answer.
    Confirming(Channel),
    Open(Channel),
    Ended,
}

impl<R: FnMut(&mut [u8])> Tunnel<R> {
    /// `random` is the source of randomness for as long as the session lives.
    pub fn new(role: Role, settings: Settings, mut random: R) -> Tunnel<R> {
        let ephemeral = Ephemeral::random(&mut random);
        let mut client_key = None;
        let (role, phase) = match role {
            Role::Client { version } => {
                let key = SecretKey::random(&mut random);
                client_key = Some(key.public());
                let phase = Phase::Ready {
                    key,
                    ephemeral,
                    granted: None,
                };
                (session::Role::Client { version }, phase)
            }
            Role::Agent {
                version,
                instance_id,
                session_id,
                properties,
                tunnel,
                key,
                grant_keys,
            } => {
                let role = session::Role::Agent {
                    version,
                    instance_id,
                    session_id,
                    properties,
                };
                let phase = Phase::Listening {
                    handshake: Handshake::agent(&key, ephemeral),
                    agent: Agent { tunnel, grant_keys },
                };
                (role, phase)
            }
        };
        Tunnel {
            session: Session::new(role, settings.session, random),
            handshake_timeout: settings.handshake_timeout,
            clock: Clock::default(),
            phase,
            client_key,
            peer_version: None,
            began: None,
            incoming: BytesMut::new(),
            unsent: BytesMut::new(),
            events: VecDeque::new(),
        }
    }

    /// The key the client made for this session, which the broker names in the
    /// grant.
    pub fn client_key(&self) -> Option<PublicKey> {
        self.client_key
    }

    /// The one way in. Says how many of a write's bytes it took: none, until the
    /// channel is open. Take all that comes out after each call.
    pub fn handle(&mut self, now: UnixMillis, input: Input<'_>) -> usize {
        self.pass(now);
        if matches!(self.phase, Phase::Ended) {
            return 0;
        }
        match input {
            Input::Connected { token } => {
                self.session
                    .handle(now, session::Input::Connected { token });
            }
            Input::Message(message) => {
                self.session.handle(now, session::Input::Message(message));
            }
            Input::Grant { grant, tunnel_key } => {
                if let Phase::Ready { granted, .. } = &mut self.phase {
                    let usable = Grant::read_unchecked(grant)
                        .is_some_and(|grant| PROTOCOLS.contains(&grant.protocol));
                    if !usable {
                        self.end(Error::UnusableGrant);
                        return 0;
                    }
                    *granted = Some((grant.into(), tunnel_key));
                    self.ask(now);
                }
            }
            Input::GrantKeys(keys) => self.grant_keys(now, keys),
            Input::Write(bytes) => return self.write(now, bytes),
        }
        0
    }

    /// The one way out: call it until it says to wait, and again at the time it
    /// says to wait until.
    pub fn poll(&mut self, now: UnixMillis) -> Output {
        self.pass(now);
        self.flush(now);
        loop {
            match self.session.poll(now) {
                session::Output::Send(frame) => return Output::Send(frame),
                session::Output::Event(event) => self.take(now, event),
                // Last, so that what is to be sent comes before the end.
                session::Output::Wait(until) => {
                    let event = self.events.pop_front();
                    let until = || Output::Wait(self.until(until));
                    return event.map_or_else(until, Output::Event);
                }
            }
        }
    }

    /// When to be called again, where the session has this to say of it.
    fn until(&self, session: Option<UnixMillis>) -> Option<UnixMillis> {
        if matches!(self.phase, Phase::Ended) {
            return None;
        }
        let own = self.deadline().map(|at| self.clock.when(at));
        [session, own].into_iter().flatten().min()
    }

    /// When the channel has to be open, by the time that has passed.
    fn deadline(&self) -> Option<u64> {
        if matches!(self.phase, Phase::Open(_) | Phase::Ended) {
            return None;
        }
        let timeout = u64::try_from(self.handshake_timeout.as_millis());
        Some(self.began?.saturating_add(timeout.unwrap_or(u64::MAX)))
    }

    /// Does what is due at a time.
    fn pass(&mut self, now: UnixMillis) {
        self.clock.set(now);
        let deadline = self.deadline();
        if deadline.is_some_and(|deadline| deadline <= self.clock.elapsed()) {
            self.end(Error::TimedOut);
        }
    }

    fn take(&mut self, now: UnixMillis, event: session::Event) {
        if matches!(self.phase, Phase::Ended) {
            return;
        }
        match event {
            session::Event::Open { peer_version } => {
                self.peer_version = Some(peer_version);
                self.began = Some(self.clock.elapsed());
                self.ask(now);
            }
            session::Event::Bytes(bytes) => {
                self.incoming.extend_from_slice(&bytes);
                while let Some(message) = noise::next(&mut self.incoming) {
                    if let Err(error) = self.message(now, &message) {
                        return self.end(error);
                    }
                }
                let checking = matches!(self.phase, Phase::Checking { .. });
                if checking && !self.incoming.is_empty() {
                    self.end(Error::Stranger(Stranger::TooSoon));
                }
            }
            session::Event::Writable => self.flush(now),
            session::Event::Ended(error) => self.end(Error::Session(error)),
        }
    }

    /// Sends the client's first message, once it can.
    fn ask(&mut self, now: UnixMillis) {
        if self.peer_version.is_none() {
            return;
        }
        match mem::replace(&mut self.phase, Phase::Ended) {
            Phase::Ready {
                key,
                ephemeral,
                granted: Some((grant, tunnel_key)),
            } => {
                let mut handshake = Handshake::client(&key, ephemeral, &tunnel_key);
                match handshake.write(grant.as_bytes()) {
                    Ok(message) => {
                        self.send(now, &message);
                        self.phase = Phase::Asked(handshake);
                    }
                    Err(_) => self.end(Error::UnusableGrant),
                }
            }
            phase => self.phase = phase,
        }
    }

    /// Takes the next whole message.
    fn message(&mut self, now: UnixMillis, message: &[u8]) -> Result<(), Error> {
        let unreadable = |_| Error::Unreadable;
        match mem::replace(&mut self.phase, Phase::Ended) {
            Phase::Listening {
                mut handshake,
                agent,
            } => {
                let grant = handshake.read(message);
                let grant = grant.map_err(|_| Error::Stranger(Stranger::FirstMessage))?;
                if !self.incoming.is_empty() {
                    return Err(Error::Stranger(Stranger::TooSoon));
                }
                if agent.grant_keys.check(&grant) == Err(Fault::UnknownKey) {
                    self.events.push_back(Event::GrantKeysNeeded);
                    self.phase = Phase::Checking {
                        handshake,
                        agent,
                        grant,
                    };
                    return Ok(());
                }
                return self.answer(now, handshake, &agent, &grant);
            }
            Phase::Asked(mut handshake) => {
                let refusal = handshake.read(message).map_err(unreadable)?;
                if !refusal.is_empty() {
                    let reason = serde_json::from_slice(&refusal);
                    return Err(reason.map_or(Error::Unreadable, Error::Refused));
                }
                let mut channel = handshake.complete().map_err(unreadable)?;
                // What shows that this end holds the key. It may as well be empty.
                let confirm = channel.write(&[]).map_err(unreadable)?;
                self.send(now, &confirm);
                self.opened(channel);
            }
            Phase::Confirming(mut channel) => {
                let bytes = channel.read(message);
                let bytes = bytes.map_err(|_| Error::Stranger(Stranger::Unconfirmed))?;
                self.opened(channel);
                self.carried(bytes);
            }
            Phase::Open(mut channel) => {
                let bytes = channel.read(message).map_err(unreadable)?;
                self.phase = Phase::Open(channel);
                self.carried(bytes);
            }
            Phase::Checking { .. } => return Err(Error::Stranger(Stranger::TooSoon)),
            // Only the client speaks first.
            Phase::Ready { .. } | Phase::Ended => return Err(Error::Unreadable),
        }
        Ok(())
    }

    fn grant_keys(&mut self, now: UnixMillis, keys: Keys) {
        match mem::replace(&mut self.phase, Phase::Ended) {
            Phase::Checking {
                handshake,
                mut agent,
                grant,
            } => {
                agent.grant_keys = keys;
                if let Err(error) = self.answer(now, handshake, &agent, &grant) {
                    self.end(error);
                }
            }
            Phase::Listening {
                handshake,
                mut agent,
            } => {
                agent.grant_keys = keys;
                self.phase = Phase::Listening { handshake, agent };
            }
            phase => self.phase = phase,
        }
    }

    /// Answers a client's first message. The answer carries nothing, or why the
    /// client is refused.
    fn answer(
        &mut self,
        now: UnixMillis,
        mut handshake: Handshake,
        agent: &Agent,
        grant: &[u8],
    ) -> Result<(), Error> {
        let reason = match agent.judge(grant, handshake.peer(), self.clock.date()) {
            Verdict::Admitted => None,
            Verdict::Refused(reason) => Some(reason),
            Verdict::Stranger(why) => return Err(Error::Stranger(why)),
        };
        let payload = reason.map(|reason| serde_json::to_vec(&reason));
        let payload = payload.transpose().expect("a reason has a JSON form");
        let answer = handshake.write(&payload.unwrap_or_default());
        self.send(now, &answer.map_err(|_| Error::Unreadable)?);
        if let Some(reason) = reason {
            return Err(Error::Refused(reason));
        }
        let channel = handshake.complete().map_err(|_| Error::Unreadable)?;
        self.phase = Phase::Confirming(channel);
        Ok(())
    }

    fn opened(&mut self, channel: Channel) {
        self.phase = Phase::Open(channel);
        let peer_version = self.peer_version.take().unwrap_or_default();
        self.events.push_back(Event::Open { peer_version });
    }

    /// Takes what a message carried, which may be nothing.
    fn carried(&mut self, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            self.events.push_back(Event::Bytes(bytes.into()));
        }
    }

    fn write(&mut self, now: UnixMillis, bytes: &[u8]) -> usize {
        let mut taken = 0;
        for piece in bytes.chunks(noise::PLAINTEXT) {
            let Phase::Open(channel) = &mut self.phase else {
                break;
            };
            if !self.unsent.is_empty() {
                break;
            }
            match channel.write(piece) {
                Ok(message) => self.send(now, &message),
                Err(_) => {
                    self.end(Error::Unreadable);
                    break;
                }
            }
            taken += piece.len();
        }
        taken
    }

    fn send(&mut self, now: UnixMillis, message: &[u8]) {
        self.unsent.extend_from_slice(message);
        self.flush(now);
    }

    /// Writes to the session what it can take of what is to be sent.
    fn flush(&mut self, now: UnixMillis) {
        if !self.unsent.is_empty() {
            let write = session::Input::Write(&self.unsent);
            let count = self.session.handle(now, write);
            self.unsent.advance(count);
        }
    }

    fn end(&mut self, error: Error) {
        self.incoming.clear();
        self.phase = Phase::Ended;
        self.events.push_back(Event::Ended(error));
    }
}

impl Agent {
    /// A refusal is only for a client that the broker vouched for (ADR 0004,
    /// decision 8), so a stranger is told apart first.
    fn judge(&self, grant: &[u8], client: Option<PublicKey>, date: u64) -> Verdict {
        let grant = match self.grant_keys.check(grant) {
            Ok(grant) => grant,
            Err(fault) => return Verdict::Stranger(Stranger::Grant(fault)),
        };
        if client != Some(grant.client_key) {
            Verdict::Stranger(Stranger::AnotherKey)
        } else if grant.tunnel != self.tunnel {
            Verdict::Stranger(Stranger::AnotherTunnel)
        } else if grant.expires.saturating_mul(1000) <= date {
            Verdict::Refused(Refusal::GrantExpired)
        } else if !PROTOCOLS.contains(&grant.protocol) {
            Verdict::Refused(Refusal::ProtocolUnsupported)
        } else {
            Verdict::Admitted
        }
    }
}
