//! The tunnel layer: zae-tunnel's own protocol, inside a session, in the client's
//! role and the agent's.
//!
//! A [`Tunnel`] is a [`Session`] whose bytes are encrypted end to end (ADR-0003-001, decision 1),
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
//! #         service: "web".into(),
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
//! the session when it has [`Event::Ended`], and logs the reason on the device.
//!
//! An open channel carries streams, each to a service of the tunnel that the client
//! names. The agent's core has the client's grants and the services the tunnel has
//! now, and tells its driver of the streams it lets through:
//!
//! ```no_run
//! # use zae_tunnel_core::{UnixMillis, tunnel::{CallError, Event, Output, Read, Tunnel}};
//! # fn client(
//! #     now: UnixMillis,
//! #     mut tunnel: Tunnel<impl FnMut(&mut [u8])>,
//! # ) -> Result<(), CallError> {
//! let stream = tunnel.open(now, "web")?;
//! let taken = tunnel.write(now, stream, b"a request")?;
//! assert_eq!(taken, 9);
//! tunnel.finish(now, stream)?;
//!
//! let mut buffer = [0; 16 * 1024];
//! loop {
//!     match tunnel.poll(now) {
//!         Output::Event(Event::Readable(stream)) => {
//!             while let Read::Bytes(count) = tunnel.read(now, stream, &mut buffer)? {
//!                 println!("{:?}", &buffer[..count]);
//!             }
//!         }
//!         Output::Event(Event::Refused { reason, .. }) => println!("{reason}"),
//!         Output::Event(_) | Output::Send(_) => {}
//!         Output::Wait(_) => return Ok(()),
//!     }
//! }
//! # }
//! ```
//!
//! The channel and its streams outlive a connection. The core pings an other end
//! that is quiet, says when the connection is dead ([`Event::Reconnect`]), and goes on
//! where it was on the next ([`Input::Connected`]). Only with the session itself do the
//! streams end ([`Event::SessionLost`]), as they do when the client ends it
//! ([`Tunnel::close`]). How soon a driver may start another session is
//! for a [`Backoff`](crate::Backoff) to say.
//!
//! A stream to another service needs a further grant first
//! ([`Tunnel::further_grant`]). While one is open, the client's core asks for a fresh grant
//! in time ([`Event::GrantNeeded`]). A grant ends, and by its own clock the agent's core
//! then holds the streams that lead to its service: nothing of them moves, either way. A
//! fresh grant lets them go on, as a client that slept past its grant gives one as it
//! wakes. With none, the agent's core closes them once the client has had
//! [`Settings::grace`] from when it was heard after the grant ended.
//!
//! Every buffer is bounded, and a stream that is not read holds up no other.

mod agent;
mod error;
mod given;
mod noise;
mod reserved;
mod streams;

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    mem,
    num::{NonZeroU16, NonZeroU64},
    time::Duration,
};

use bytes::{Buf, Bytes, BytesMut};

pub use crate::yamux::{Read, StreamId};
use crate::{
    UnixMillis,
    clock::Clock,
    grant::{Fault, Grant, Keys, Protocol, PublicKey, Refusal},
    session::{self, Frame, Session},
};
use agent::{Agent, GRANTS};
pub use error::{CallError, Error, Stranger};
use given::Given;
pub use noise::SecretKey;
use noise::{Channel, Encryption, Handshake};
use streams::{Happened, Streams};

/// The encryption protocols a core speaks, in either role, the one it prefers first: what a
/// client offers, and an agent reports (ADR-0003-001, decisions 9 and 10). The second is first
/// since the written review of `docs/research/2026-12-10-security-review-of-the-hybrid-key-exchange.md`,
/// so a session between two ends of this release has the hybrid key exchange with nothing
/// set, and an end that has the first alone still gets it (spec #310, decision 20).
pub const PROTOCOLS: [Protocol; 2] = [Protocol::NoiseIkHfs, Protocol::NoiseIk];

/// The least that a message of the channel encrypts where there is as much.
const PIECE: usize = 64;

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
        /// The id AWS gave the device.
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
        /// The services the tunnel has, by their names.
        services: BTreeSet<String>,
        /// The encryption protocols the tunnel accepts, the one it prefers first. A client's
        /// first message is read with each in turn, and one the core does not speak is passed
        /// over.
        protocols: Vec<Protocol>,
    },
}

impl Role {
    /// Which end it is of the session under it.
    fn session(&self) -> session::Role {
        match self.clone() {
            Role::Client { version } => session::Role::Client { version },
            Role::Agent {
                version,
                instance_id,
                session_id,
                properties,
                ..
            } => session::Role::Agent {
                version,
                instance_id,
                session_id,
                properties,
            },
        }
    }
}

/// What a tunnel's session does that its driver may change. There is no setting
/// that sends anything unencrypted.
#[derive(Clone, Debug)]
pub struct Settings {
    pub session: session::Settings,
    /// How long the channel may take to open, from the time the session is open, and
    /// how long a further grant's key may take to be known.
    pub handshake_timeout: Duration,
    /// How long the other end is not heard, while streams are open, before it is
    /// pinged.
    pub ping_in_use: Duration,
    /// The same while no stream is open.
    pub ping_idle: Duration,
    /// How long the other end may not be heard before the session is taken to be gone:
    /// the agent then ends it and tells AWS, and a client no longer resumes it, and opens
    /// another session on its next connection. AWS does not end a session whose client is
    /// gone while the agent holds its channel: `docs/research/2026-12-04-aws-session-behaviour.md`.
    /// The agent keeps a plain session as long, and no longer (the owner, 2026-12-05, on
    /// #105): AWS's client says nothing while it carries nothing, so the agent cannot tell
    /// one that is quiet from one that is gone.
    pub away: Duration,
    /// How long the client has, from when it is heard after a service's grant ran out, to
    /// give a fresh one before the agent closes the service's streams. They move nothing
    /// meanwhile, so a client that slept past its grant asks for one as it wakes, and its
    /// streams go on. It is time for the client's sign-in to be renewed and the broker to
    /// answer.
    pub grace: Duration,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            session: session::Settings {
                message_size: const { NonZeroU16::new(16 * 1024).unwrap() },
                answer_timeout: Some(Duration::from_secs(5)),
                ..session::Settings::default()
            },
            handshake_timeout: Duration::from_secs(15),
            ping_in_use: Duration::from_secs(15),
            ping_idle: Duration::from_secs(60),
            away: Duration::from_secs(22 * 60),
            grace: Duration::from_secs(60),
        }
    }
}

/// What goes in, beside the time.
pub enum Input<'a> {
    /// A WebSocket to the session's stream address is open.
    Connected { token: &'a str },
    /// The WebSocket closed, or the driver could not open one. It is the driver that
    /// hears AWS's side of a WebSocket, so a ping of the WebSocket's own that
    /// AWS does not answer is this too.
    Disconnected,
    /// The session is gone, as the broker says, or AWS's service outside the session.
    Lost,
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
    /// The services the agent's tunnel has now. A stream that is open stays so.
    Services(BTreeSet<String>),
    /// The encryption protocols the agent's tunnel accepts now, the one it prefers first, as
    /// after its device required the hybrid key exchange (ADR-0003-001, decision 9). A session
    /// whose handshake is in another ends, and a client's first message is read with these.
    Protocols(Vec<Protocol>),
    /// The [rate cap](session::Settings::rate_cap) from now on, for what all streams send
    /// together. The tunnel layer's own messages, its pings and what makes room for the
    /// other end to send are not under it.
    RateCap(Option<NonZeroU64>),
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

/// What became of the channel between the two ends, and of its streams.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Event {
    /// The channel is open. It comes once, and first.
    Open {
        /// The version the other end reports, in AWS's numbering.
        peer_version: String,
    },
    /// An agent's core needs the broker's key set as it is now: a client's grant
    /// names a key it does not know. It does not come again before the keys did.
    GrantKeysNeeded,
    /// A client opened a stream to a service, for the agent's driver to connect.
    Opened { stream: StreamId, service: String },
    /// A client's core needs a fresh grant for a service, for [`Tunnel::further_grant`]: the
    /// one that its agent holds runs out, and a stream to the service is open. It comes
    /// again while there is none.
    GrantNeeded { service: String },
    /// The agent took a further grant, so a stream to its service can be opened.
    Granted { service: String },
    /// The agent refused a further grant, which changes nothing else.
    GrantRefused { service: String, reason: Refusal },
    /// More of a stream can be read, or its end. It comes again only when more
    /// came in, so a driver reads until [`Read::Waiting`] or [`Read::Ended`].
    Readable(StreamId),
    /// A stream that did not take all of a write can take more.
    Writable(StreamId),
    /// The other end reset a stream, which is over.
    Reset(StreamId),
    /// The agent refused a stream that this client opened, and that is over: at once, or
    /// as its service's grant ran out and no fresh one came ([`Refusal::GrantExpired`]). An
    /// agent's core says it too, and only of a stream it had let through whose grant then
    /// ran out.
    Refused { stream: StreamId, reason: Refusal },
    /// The session is gone or was ended, and the stream with it, for the reason that the
    /// [`Event::Ended`] after it gives too. What came in can still be read.
    SessionLost { stream: StreamId, error: Error },
    /// The connection closed or is dead, and another is wanted now, as
    /// [`session::Event::Reconnect`] says.
    Reconnect,
    /// The channel has ended. Nothing follows, so a client that is refused has the
    /// reason before its agent says this, unless it does not take it in the time that
    /// the channel has to open.
    Ended(Error),
}

/// One session, encrypted end to end.
pub struct Tunnel<R> {
    session: Session<R>,
    handshake_timeout: Duration,
    ping_in_use: Duration,
    ping_idle: Duration,
    away: Duration,
    /// The setting's, in milliseconds.
    grace: u64,
    clock: Clock,
    phase: Phase,
    /// The client's only.
    client_key: Option<PublicKey>,
    /// The agent's only.
    agent: Option<Agent>,
    /// The further grant that waits for the key it names, in the agent's role, and
    /// since when by the time that has passed. The messages that follow it wait.
    checking: Option<(Vec<u8>, u64)>,
    /// The services that the agent holds a grant for. The client's only, as the next is.
    grants: BTreeMap<String, Given>,
    /// The services of the further grants that the agent has not answered, and when each
    /// grant runs out, in Unix seconds.
    asked: VecDeque<(String, u64)>,
    /// The version the other end said it has, once the session is open.
    peer_version: Option<String>,
    /// When the session was open, by the time that has passed.
    began: Option<u64>,
    /// Since when the client ends it, by the time that has passed.
    closing: Option<u64>,
    /// The client has another connection, and says so to an agent that has stopped
    /// sending, whether or not it has anything to send.
    resumed: bool,
    /// What came in and is not a whole message.
    incoming: BytesMut,
    /// What is encrypted, and the session had no room for. While there is some, no
    /// more is.
    unsent: BytesMut,
    /// What is to be encrypted next.
    buffer: Vec<u8>,
    /// Once the channel is open, and after it has ended.
    streams: Option<Streams>,
    events: VecDeque<Event>,
    /// The streams that the agent closed. They are told of first, so that a client that
    /// takes what is sent as slowly as it can holds none of them open.
    closed: VecDeque<StreamId>,
    /// Why the channel ended, to be put out after all else. Where the other end is to
    /// know, it does first, if it comes by its answer in time.
    ended: Option<Error>,
}

enum Phase {
    /// The client's, until the session is open and it has a grant.
    Ready {
        key: SecretKey,
        /// The grant, and the handshake for the encryption protocol it names.
        granted: Option<(String, Handshake)>,
    },
    /// The client's, until the agent answers.
    Asked(Handshake),
    /// The agent's, until the client's first message: the tunnel's key and the encryption
    /// protocols it accepts.
    Listening {
        key: SecretKey,
        protocols: Vec<Protocol>,
    },
    /// The agent's, until it has the key that the client's grant names.
    Checking {
        handshake: Handshake,
        grant: Vec<u8>,
    },
    /// The agent's, until the client shows that it holds the key its grant names.
    /// Whoever saw a client's first message can play it again, and cannot read the
    /// answer.
    Confirming(Channel),
    Open(Channel),
    Ended,
}

/// What an end has that the other has not, as it begins.
struct End {
    phase: Phase,
    client_key: Option<PublicKey>,
    agent: Option<Agent>,
}

impl End {
    /// What a handshake draws is drawn once its encryption protocol is known: at the
    /// client with its grant, and at the agent with the client's first message.
    fn new(role: Role, random: &mut impl FnMut(&mut [u8])) -> End {
        match role {
            Role::Client { .. } => {
                let key = SecretKey::random(random);
                End {
                    client_key: Some(key.public()),
                    phase: Phase::Ready { key, granted: None },
                    agent: None,
                }
            }
            Role::Agent {
                tunnel,
                key,
                grant_keys,
                services,
                protocols,
                ..
            } => End {
                phase: Phase::Listening { key, protocols },
                client_key: None,
                agent: Some(Agent::new(tunnel, grant_keys, services)),
            },
        }
    }
}

impl<R: FnMut(&mut [u8])> Tunnel<R> {
    /// `random` is the source of randomness for as long as the session lives.
    pub fn new(role: Role, settings: Settings, mut random: R) -> Tunnel<R> {
        let session = role.session();
        let end = End::new(role, &mut random);
        let session = Session::new(session, settings.session.clone(), random);
        Tunnel::on(session, end, &settings)
    }

    /// One that went on as it arrived, and whose client reported a version if it is open.
    pub(crate) fn arrived(
        now: UnixMillis,
        mut session: Session<R>,
        role: Role,
        settings: Settings,
        peer_version: Option<String>,
    ) -> Tunnel<R> {
        session.arrived();
        session.settle(settings.session.clone());
        let end = End::new(role, session.random());
        let mut tunnel = Tunnel::on(session, end, &settings);
        tunnel.pass(now);
        if let Some(peer_version) = peer_version {
            tunnel.take(now, session::Event::Open { peer_version });
        }
        tunnel
    }

    fn on(session: Session<R>, end: End, settings: &Settings) -> Tunnel<R> {
        let End {
            phase,
            client_key,
            agent,
        } = end;
        // So much that a message of the channel fills one of the session's.
        let message_size: usize = settings.session.message_size.get().into();
        let piece = message_size.saturating_sub(noise::OVERHEAD).max(PIECE);
        Tunnel {
            session,
            handshake_timeout: settings.handshake_timeout,
            ping_in_use: settings.ping_in_use,
            ping_idle: settings.ping_idle,
            away: settings.away,
            grace: u64::try_from(settings.grace.as_millis()).unwrap_or(u64::MAX),
            clock: Clock::default(),
            phase,
            client_key,
            agent,
            checking: None,
            grants: BTreeMap::new(),
            asked: VecDeque::new(),
            peer_version: None,
            began: None,
            closing: None,
            resumed: false,
            incoming: BytesMut::new(),
            unsent: BytesMut::new(),
            buffer: vec![0; piece],
            streams: None,
            events: VecDeque::new(),
            closed: VecDeque::new(),
            ended: None,
        }
    }

    /// The key the client made for this session, which the broker names in the
    /// grant.
    pub fn client_key(&self) -> Option<PublicKey> {
        self.client_key
    }

    /// The id of this end, which the first frame of each connection carries. An agent's
    /// driver asks AWS for the channel with it.
    pub fn client_id(&self) -> String {
        self.session.client_id()
    }

    /// Whether the other end has all that this one was given to send, as it acknowledged
    /// or as a stream that was reset no longer needs. While it does not, a driver that
    /// lets go of a session that it is done with loses something.
    pub fn is_delivered(&self) -> bool {
        let sent = self.streams.as_ref().is_none_or(Streams::is_sent);
        sent && self.unsent.is_empty() && self.session.is_answered()
    }

    /// For how long the other end has not been heard, over whatever connections there
    /// were meanwhile. An other end that is there is pinged, so what says nothing for long
    /// is away, or keeps nothing of the session any more.
    pub fn unheard(&mut self, now: UnixMillis) -> Duration {
        self.pass(now);
        // The session's clock moves only when it is called, and a core that has nothing
        // to do is not called: an agent whose client is away waits on nothing.
        self.session.pass(now);
        Duration::from_millis(self.session.unheard())
    }

    /// Whether the other end has not been heard for as long as [`Settings::away`] says,
    /// so that the session is taken to be gone.
    pub fn is_away(&mut self, now: UnixMillis) -> bool {
        self.unheard(now) >= self.away
    }

    /// The way in for all but the streams. Take all that comes out after each call.
    pub fn handle(&mut self, now: UnixMillis, input: Input<'_>) {
        self.pass(now);
        if matches!(self.phase, Phase::Ended) && !self.is_parting() {
            return;
        }
        match input {
            Input::Connected { token } => {
                self.resumed = self.agent.is_none();
                self.session
                    .handle(now, session::Input::Connected { token });
                // Nothing pings before the channel is open.
                if self.resumed && !matches!(self.phase, Phase::Open(_)) {
                    self.session.acknowledge_again();
                }
            }
            Input::Disconnected => {
                self.session.handle(now, session::Input::Disconnected);
            }
            Input::Lost => {
                self.session.handle(now, session::Input::Lost);
            }
            Input::Message(message) => {
                self.session.handle(now, session::Input::Message(message));
            }
            Input::Grant { grant, tunnel_key } => {
                if let Phase::Ready { key, granted } = &mut self.phase {
                    let read = usable(grant);
                    let encryption = read
                        .as_ref()
                        .and_then(|read| Encryption::of(&read.protocol));
                    let (Some(read), Some(encryption)) = (read, encryption) else {
                        return self.end(Error::UnusableGrant);
                    };
                    let given = Given::new(read.expires, &self.clock);
                    self.grants = BTreeMap::from([(read.service, given)]);
                    let random = self.session.random();
                    let handshake = Handshake::client(encryption, key, random, &tunnel_key);
                    *granted = Some((grant.into(), handshake));
                    self.ask(now);
                }
            }
            Input::GrantKeys(keys) => self.grant_keys(now, keys),
            Input::RateCap(cap) => {
                self.session.handle(now, session::Input::RateCap(cap));
            }
            Input::Services(services) => {
                if let Some(agent) = &mut self.agent {
                    agent.services = services;
                }
            }
            Input::Protocols(accepted) => {
                match &mut self.phase {
                    Phase::Listening { protocols, .. } => {
                        *protocols = accepted;
                        return;
                    }
                    // A session that has ended keeps its reason, and a refusal still on
                    // its way to the client goes on.
                    Phase::Ended => return,
                    _ => {}
                }
                let of_the_session = self.agent.as_ref().and_then(|agent| agent.protocol);
                if of_the_session.is_some_and(|protocol| !accepted.contains(protocol)) {
                    self.end(Error::NotAccepted);
                }
            }
        }
    }

    /// Whether the agent holds a grant for a service that has not run out, as far as this
    /// client knows. A stream to any other needs [a further one](Tunnel::further_grant)
    /// first.
    pub fn holds_grant(&mut self, now: UnixMillis, service: &str) -> bool {
        self.pass(now);
        let given = self.grants.get(service);
        given.is_some_and(|given| !given.ran_out(&self.clock))
    }

    /// Sends the agent a further grant, which the broker gave the client for its key
    /// and for another service, or a fresh one for a service, which keeps its streams open
    /// for longer. [`Event::Granted`] or [`Event::GrantRefused`] answers each, in their
    /// order.
    pub fn further_grant(&mut self, now: UnixMillis, grant: &str) -> Result<(), CallError> {
        let asked = self.asked.len();
        self.client_streams(now)?;
        let Some(read) = usable(grant) else {
            return Err(CallError::UnusableGrant);
        };
        let (clock, streams) = (&self.clock, &self.streams);
        self.grants.retain(|service, given| {
            let used = |streams: &Streams| !streams.to(service).is_empty();
            !given.ran_out(clock) || streams.as_ref().is_some_and(used)
        });
        // What the agent holds if it takes them all.
        let unanswered = self.asked.iter().map(|(service, _)| service);
        let mut held: BTreeSet<_> = self.grants.keys().chain(unanswered).collect();
        held.insert(&read.service);
        if asked >= GRANTS || held.len() > GRANTS {
            return Err(CallError::TooManyGrants);
        }
        self.client_streams(now)?.further_grant(grant)?;
        self.asked.push_back((read.service, read.expires));
        Ok(())
    }

    /// Opens a stream to a service, which can be written to at once. The agent may
    /// refuse it, as [`Event::Refused`] then says, and does where it has not yet taken
    /// the further grant for the service, as [`Event::Granted`] says that it did.
    pub fn open(&mut self, now: UnixMillis, service: &str) -> Result<StreamId, CallError> {
        let stream = self.client_streams(now)?.open(service)?;
        if let Some(given) = self.grants.get_mut(service) {
            given.wake(&self.clock);
        }
        Ok(stream)
    }

    /// Takes what fits of the bytes and says how much that was. If it was not all
    /// of them, [`Event::Writable`] says when the stream can take more.
    pub fn write(
        &mut self,
        now: UnixMillis,
        stream: StreamId,
        bytes: &[u8],
    ) -> Result<usize, CallError> {
        self.open_streams(now)?.write(stream, bytes)
    }

    /// Reads what came in, into a buffer that is not empty, and makes room for the
    /// other end to send more. What came in can be read after the channel ended.
    pub fn read(
        &mut self,
        now: UnixMillis,
        stream: StreamId,
        buffer: &mut [u8],
    ) -> Result<Read, CallError> {
        self.pass(now);
        let streams = self.streams.as_mut().ok_or(CallError::NoChannel)?;
        match streams.read(stream, buffer) {
            Ok(Read::Waiting) if matches!(self.phase, Phase::Ended) => Err(CallError::NoChannel),
            read => read,
        }
    }

    /// Ends what this end sends on a stream, once what it took has gone out. What
    /// the other end sends can still be read.
    pub fn finish(&mut self, now: UnixMillis, stream: StreamId) -> Result<(), CallError> {
        self.open_streams(now)?.finish(stream)
    }

    /// Ends a stream at once at both ends, with what it holds.
    pub fn reset(&mut self, now: UnixMillis, stream: StreamId) {
        if let Ok(streams) = self.open_streams(now) {
            streams.reset(stream);
        }
    }

    /// Ends the session, in the client's role, with all that its streams hold.
    /// [`Event::Ended`] comes once the agent knows, or when that takes too long.
    pub fn close(&mut self, now: UnixMillis) {
        self.pass(now);
        if self.agent.is_some() || matches!(self.phase, Phase::Ended) {
            return;
        }
        if let (Phase::Open(channel), Some(streams)) = (&mut self.phase, &mut self.streams) {
            streams.go_away();
            loop {
                let count = streams.transmit(&mut self.buffer);
                let message = channel.write(&self.buffer[..count]);
                let Some(message) = message.ok().filter(|_| count > 0) else {
                    break;
                };
                self.unsent.extend_from_slice(&message);
            }
            self.closing = Some(self.clock.elapsed());
        }
        self.end(Error::Closed);
    }

    /// Refuses a stream that the agent's core let through, for what only its driver knows.
    /// It is over, and the client is told the reason.
    pub fn refuse(
        &mut self,
        now: UnixMillis,
        stream: StreamId,
        reason: Refusal,
    ) -> Result<(), CallError> {
        if self.agent.is_none() {
            return Err(CallError::NotTheAgent);
        }
        let streams = self.open_streams(now)?;
        if !streams.all().any(|open| open == stream) {
            return Err(CallError::NoStream);
        }
        streams.refuse(stream, reason);
        Ok(())
    }

    /// The streams, for what only the client does.
    fn client_streams(&mut self, now: UnixMillis) -> Result<&mut Streams, CallError> {
        match self.agent {
            Some(_) => Err(CallError::NotTheClient),
            None => self.open_streams(now),
        }
    }

    /// The streams, while the channel is open.
    fn open_streams(&mut self, now: UnixMillis) -> Result<&mut Streams, CallError> {
        self.pass(now);
        let streams = self.streams.as_mut();
        let open = matches!(self.phase, Phase::Open(_));
        streams.filter(|_| open).ok_or(CallError::NoChannel)
    }

    /// The way out: call it until it says to wait, and again at the time it says to
    /// wait until.
    pub fn poll(&mut self, now: UnixMillis) -> Output {
        self.pass(now);
        if self.is_over() {
            return Output::Wait(None);
        }
        if let Some(stream) = self.closed.pop_front() {
            let reason = Refusal::GrantExpired;
            return Output::Event(Event::Refused { stream, reason });
        }
        self.transmit(now);
        loop {
            match self.session.poll(now) {
                session::Output::Send(frame) => return Output::Send(frame),
                session::Output::Event(event) => self.take(now, event),
                // Last, so that what is to be sent comes before the end.
                session::Output::Wait(until) => {
                    if let Some(event) = self.next_event() {
                        return Output::Event(event);
                    }
                    let ping = self.ping_in();
                    self.resumed = false;
                    if let (Some(0), Some(streams)) = (ping, &mut self.streams) {
                        streams.ping();
                    }
                    if !self.transmit(now) {
                        return Output::Wait(self.until(until, ping));
                    }
                }
            }
        }
    }

    /// The next thing that the driver is to know.
    fn next_event(&mut self) -> Option<Event> {
        loop {
            if let Some(event) = self.events.pop_front() {
                return Some(event);
            }
            let open = matches!(self.phase, Phase::Open(_));
            let messages = open && self.checking.is_none();
            let streams = self.streams.as_mut();
            match streams.map(|streams| streams.next(messages)) {
                Some(Ok(Some(happened))) => self.happened(happened),
                Some(Err(error)) if open => self.end(error),
                _ if self.is_parting() => return None,
                _ => {
                    let error = self.ended.take()?;
                    if let Some(streams) = &mut self.streams {
                        if let Error::Session(_) | Error::Closed = error {
                            let lost = streams.all().map(|stream| Event::SessionLost {
                                stream,
                                error: error.clone(),
                            });
                            self.events.extend(lost);
                        }
                        streams.abandon();
                    }
                    self.events.push_back(Event::Ended(error));
                }
            }
        }
    }

    fn happened(&mut self, happened: Happened) {
        match happened {
            Happened::Event(event) => self.events.extend(event),
            Happened::Message((kind, body)) => {
                if let Err(error) = self.reserved(kind, &body) {
                    self.end(error);
                }
            }
            Happened::Named(stream, name) => self.named(stream, &name),
        }
    }

    /// Takes a message of the reserved stream. One of a type that this end does not
    /// take is passed over.
    fn reserved(&mut self, kind: u8, body: &[u8]) -> Result<(), Error> {
        let Some(streams) = &mut self.streams else {
            return Ok(());
        };
        match (kind, &self.agent) {
            (reserved::SUPPORTS, _) => streams.takes(body),
            (reserved::GRANT, Some(_)) => self.check_further(body, true)?,
            (reserved::GRANT_ANSWER, None) => {
                let asked = self.asked.pop_front();
                let (service, runs_out) = asked.ok_or(Error::Violation("an answer to no grant"))?;
                self.events.push_back(match body {
                    [] => {
                        let known = self.grants.get(&service);
                        if known.is_none_or(|known| known.expires() < runs_out) {
                            let given = Given::new(runs_out, &self.clock);
                            self.grants.insert(service.clone(), given);
                        }
                        Event::Granted { service }
                    }
                    _ => {
                        let reason = reserved::read_reason(body)?;
                        Event::GrantRefused { service, reason }
                    }
                });
            }
            (reserved::REFUSED, None) => {
                if let Some((event, reason, service)) = streams.refused(body)? {
                    // By the agent's clock, which is the one that counts.
                    if reason == Refusal::GrantExpired {
                        self.grants.remove(&service);
                    }
                    self.events.push_back(event);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Answers a further grant, or asks for the key that it names.
    fn check_further(&mut self, grant: &[u8], ask: bool) -> Result<(), Error> {
        // A grant whose held streams ended since leaves its place first.
        self.close_run_out();
        let (Some(streams), Some(agent)) = (&mut self.streams, &mut self.agent) else {
            return Ok(());
        };
        match agent.admit(grant, &self.clock) {
            Err(Error::Stranger(Stranger::Grant(Fault::UnknownKey))) if ask => {
                self.events.push_back(Event::GrantKeysNeeded);
                self.checking = Some((grant.into(), self.clock.elapsed()));
            }
            admitted => streams.answer_grant(admitted?),
        }
        // Streams that a fresh grant lets go move at once.
        self.close_run_out();
        Ok(())
    }

    /// Takes a stream of the client's to a service, or refuses it.
    fn named(&mut self, stream: StreamId, name: &[u8]) {
        let (Some(streams), Some(agent)) = (&mut self.streams, &self.agent) else {
            return;
        };
        match agent.refusal(name, &self.clock) {
            Some(reason) => streams.refuse(stream, reason),
            None => {
                let service: String = String::from_utf8_lossy(name).into();
                streams.leads(stream, &service);
                self.events.push_back(Event::Opened { stream, service });
                // The rest may have come in with the name.
                self.events.push_back(Event::Readable(stream));
            }
        }
    }

    /// In how many milliseconds the other end is to be pinged, where it has been quiet
    /// for as long as it has.
    fn ping_in(&self) -> Option<u64> {
        let (Phase::Open(_), Some(streams)) = (&self.phase, &self.streams) else {
            return None;
        };
        if !streams.can_ping() {
            return None;
        }
        let interval = match streams.in_use() {
            _ if self.resumed => Duration::ZERO,
            true => self.ping_in_use,
            false => self.ping_idle,
        };
        let interval = u64::try_from(interval.as_millis()).unwrap_or(u64::MAX);
        Some(interval.saturating_sub(self.session.quiet()?))
    }

    /// When to be called again, where the session has this to say of it, and the other
    /// end is to be pinged in so many milliseconds.
    fn until(&self, session: Option<UnixMillis>, ping: Option<u64>) -> Option<UnixMillis> {
        let own = [self.deadline(), self.grants_due()].into_iter().flatten();
        let own = own.min().map(|at| self.clock.when(at));
        let ping = ping.map(|left| self.clock.when(self.clock.elapsed().saturating_add(left)));
        [session, own, ping].into_iter().flatten().min()
    }

    /// When there is something to do about a grant, by the time that has passed.
    fn grants_due(&self) -> Option<u64> {
        match (&self.phase, &self.agent) {
            (Phase::Open(_), Some(agent)) => agent.next_run_out(self.grace),
            (Phase::Open(_), None) => self.grants.values().filter_map(Given::due).min(),
            _ => None,
        }
    }

    /// When the channel has to be open, a further grant's key known, or the other end
    /// told of the end, by the time that has passed.
    fn deadline(&self) -> Option<u64> {
        let began = match self.phase {
            Phase::Ended if !self.is_parting() => None,
            Phase::Open(_) => self.checking.as_ref().map(|(_, since)| *since),
            _ => self.closing.or(self.began),
        };
        let timeout = u64::try_from(self.handshake_timeout.as_millis());
        Some(began?.saturating_add(timeout.unwrap_or(u64::MAX)))
    }

    /// Does what is due at a time.
    fn pass(&mut self, now: UnixMillis) {
        self.clock.set(now);
        let deadline = self.deadline();
        if deadline.is_some_and(|deadline| deadline <= self.clock.elapsed()) {
            match self.phase {
                // The other end did not take it.
                Phase::Ended => self.abandon(),
                Phase::Open(_) => self.end(Error::KeysTimedOut),
                _ => self.end(Error::TimedOut),
            }
        }
        if self.agent.is_some() {
            // So that it knows when the client was last heard.
            self.session.pass(now);
        }
        self.close_run_out();
        self.renew();
    }

    /// Asks for the fresh grants that are due, in the client's role.
    fn renew(&mut self) {
        let (Phase::Open(_), Some(streams)) = (&self.phase, &self.streams) else {
            return;
        };
        for (service, given) in &mut self.grants {
            if !given.is_due(&self.clock) {
                continue;
            }
            if streams.to(service).is_empty() {
                given.rest();
                continue;
            }
            given.wait(&self.clock);
            if !self.asked.iter().any(|(asked, _)| asked == service) {
                let service = service.clone();
                self.events.push_back(Event::GrantNeeded { service });
            }
        }
    }

    /// Holds the streams of the services whose grants ran out, in the agent's role, lets
    /// them go where a fresh grant came, and closes those that no fresh grant came for in
    /// the time the client had.
    fn close_run_out(&mut self) {
        let (Phase::Open(_), Some(streams), Some(agent)) =
            (&self.phase, &mut self.streams, &mut self.agent)
        else {
            return;
        };
        let has_streams = |service: &str| !streams.to(service).is_empty();
        for service in agent.run_out(&self.clock, has_streams) {
            for stream in streams.to(&service) {
                streams.hold(stream);
            }
        }
        for service in agent.renewed() {
            for stream in streams.to(&service) {
                streams.let_go(stream);
            }
        }
        let heard = self.clock.elapsed().saturating_sub(self.session.unheard());
        let reason = Refusal::GrantExpired;
        for service in agent.overdue(&self.clock, heard, self.grace) {
            for stream in streams.to(&service) {
                streams.close(stream, reason);
                self.closed.push_back(stream);
            }
        }
    }

    /// Whether the channel ended, and the driver knows.
    fn is_over(&self) -> bool {
        matches!(self.phase, Phase::Ended) && self.ended.is_none() && self.events.is_empty()
    }

    /// Whether the channel ended and the other end does not know: the client does not
    /// have the agent's refusal, or the agent that the client ended it.
    fn is_parting(&self) -> bool {
        let tells = match self.ended {
            Some(Error::Refused(_)) => self.agent.is_some(),
            Some(Error::Closed) => self.closing.is_some(),
            _ => false,
        };
        let has_it = self.unsent.is_empty() && self.session.is_answered();
        tells && !has_it
    }

    fn take(&mut self, now: UnixMillis, event: session::Event) {
        if matches!(self.phase, Phase::Ended) {
            // What the other end is to know takes a connection too.
            if event == session::Event::Reconnect && self.is_parting() {
                self.events.push_back(Event::Reconnect);
            }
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
            session::Event::Writable => {
                self.transmit(now);
            }
            session::Event::Reconnect => self.events.push_back(Event::Reconnect),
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
                granted: Some((grant, mut handshake)),
                ..
            } => match handshake.write(grant.as_bytes()) {
                Ok(message) => {
                    self.send(now, &message);
                    self.phase = Phase::Asked(handshake);
                }
                Err(snow::Error::Rng) => self.end(Error::TooFewRandomBytes),
                Err(_) => self.end(Error::UnusableGrant),
            },
            phase => self.phase = phase,
        }
    }

    /// Takes the next whole message.
    fn message(&mut self, now: UnixMillis, message: &[u8]) -> Result<(), Error> {
        let unreadable = |_| Error::Unreadable;
        match mem::replace(&mut self.phase, Phase::Ended) {
            Phase::Listening { key, protocols } => {
                let random = self.session.random();
                let read = Handshake::agent(&protocols, &key, message, random);
                let (handshake, grant) = read.ok_or(Error::Stranger(Stranger::FirstMessage))?;
                if !self.incoming.is_empty() {
                    return Err(Error::Stranger(Stranger::TooSoon));
                }
                return self.check(now, handshake, grant, true);
            }
            Phase::Asked(mut handshake) => {
                let refusal = handshake.read(message).map_err(unreadable)?;
                if !refusal.is_empty() {
                    return Err(Error::Refused(reserved::read_reason(&refusal)?));
                }
                let mut channel = handshake.complete().map_err(unreadable)?;
                // What shows that this end holds the key. It may as well be empty.
                let confirm = channel.write(&[]).map_err(unreadable)?;
                self.send(now, &confirm);
                self.opened(channel, Streams::client());
            }
            Phase::Confirming(mut channel) => {
                let bytes = channel.read(message);
                let bytes = bytes.map_err(|_| Error::Stranger(Stranger::Unconfirmed))?;
                self.opened(channel, Streams::agent());
                self.carried(&bytes);
            }
            Phase::Open(mut channel) => {
                let bytes = channel.read(message).map_err(unreadable)?;
                self.phase = Phase::Open(channel);
                self.carried(&bytes);
            }
            Phase::Checking { .. } => return Err(Error::Stranger(Stranger::TooSoon)),
            // Only the client speaks first.
            Phase::Ready { .. } | Phase::Ended => return Err(Error::Unreadable),
        }
        Ok(())
    }

    fn grant_keys(&mut self, now: UnixMillis, keys: Keys) {
        if let Some(agent) = &mut self.agent {
            agent.grant_keys = keys;
        }
        match mem::replace(&mut self.phase, Phase::Ended) {
            Phase::Checking { handshake, grant } => {
                if let Err(error) = self.check(now, handshake, grant, false) {
                    self.end(error);
                }
            }
            phase => self.phase = phase,
        }
        if let Some((grant, _)) = self.checking.take()
            && let Err(error) = self.check_further(&grant, false)
        {
            self.end(error);
        }
    }

    /// Answers a client's first message, or asks for the key that its grant names.
    /// The answer carries nothing, or why the client is refused.
    fn check(
        &mut self,
        now: UnixMillis,
        mut handshake: Handshake,
        grant: Vec<u8>,
        ask: bool,
    ) -> Result<(), Error> {
        let agent = self.agent.as_mut().ok_or(Error::Unreadable)?;
        agent.client = handshake.peer();
        agent.protocol = Some(handshake.protocol());
        let reason = match agent.admit(&grant, &self.clock) {
            Err(Error::Stranger(Stranger::Grant(Fault::UnknownKey))) if ask => {
                self.events.push_back(Event::GrantKeysNeeded);
                self.phase = Phase::Checking { handshake, grant };
                return Ok(());
            }
            admitted => admitted?,
        };
        let payload = reason.map(reserved::reason).unwrap_or_default();
        let answer = handshake.write(&payload).map_err(|error| match error {
            snow::Error::Rng => Error::TooFewRandomBytes,
            _ => Error::Unreadable,
        });
        self.send(now, &answer?);
        if let Some(reason) = reason {
            return Err(Error::Refused(reason));
        }
        let channel = handshake.complete().map_err(|_| Error::Unreadable)?;
        self.phase = Phase::Confirming(channel);
        Ok(())
    }

    fn opened(&mut self, channel: Channel, streams: Streams) {
        self.phase = Phase::Open(channel);
        self.streams = Some(streams);
        let peer_version = self.peer_version.take().unwrap_or_default();
        self.events.push_back(Event::Open { peer_version });
    }

    /// Takes what a message carried, which may be nothing.
    fn carried(&mut self, bytes: &[u8]) {
        if let Some(streams) = &mut self.streams {
            streams.receive(bytes);
        }
    }

    /// Writes to the session what it has room for, and says whether there was any.
    fn transmit(&mut self, now: UnixMillis) -> bool {
        self.session.pass(now);
        let mut any = self.flush(now);
        while self.unsent.is_empty()
            && let (Phase::Open(channel), Some(streams)) = (&mut self.phase, &mut self.streams)
        {
            let (count, capped) = match self.session.is_capped() {
                false => (streams.transmit(&mut self.buffer), false),
                true => {
                    let size = self.session.message_size();
                    let piece = size.saturating_sub(noise::OVERHEAD).max(PIECE);
                    let buffer = &mut self.buffer[..piece];
                    match streams.transmit_ahead(buffer) {
                        0 if self.session.has_room() => (streams.transmit_whole(buffer), true),
                        count => (count, false),
                    }
                }
            };
            if count == 0 {
                break;
            }
            match channel.write(&self.buffer[..count]) {
                Ok(message) => {
                    if capped {
                        self.session.spend(message.len());
                    }
                    self.send(now, &message);
                }
                Err(_) => self.end(Error::Unreadable),
            }
            any = true;
        }
        any
    }

    fn send(&mut self, now: UnixMillis, message: &[u8]) {
        self.unsent.extend_from_slice(message);
        self.flush(now);
    }

    /// Writes to the session what it can take of what is encrypted, and says whether
    /// there was any.
    fn flush(&mut self, now: UnixMillis) -> bool {
        if self.unsent.is_empty() {
            return false;
        }
        let count = self.session.write_uncapped(now, &self.unsent);
        self.unsent.advance(count);
        count > 0
    }

    fn end(&mut self, error: Error) {
        self.incoming.clear();
        self.phase = Phase::Ended;
        // What came in before the session ended comes out, and nothing of a channel
        // that went wrong.
        let ended = matches!(error, Error::Session(_) | Error::Closed);
        if let (Some(streams), false) = (&mut self.streams, ended) {
            streams.abandon();
        }
        self.ended = Some(error);
        if !self.is_parting() {
            self.abandon();
        }
    }

    /// Nothing more is to be sent.
    fn abandon(&mut self) {
        self.unsent.clear();
        self.session.abandon();
    }
}

/// What a grant says, if it can be read and is for a protocol that a client supports.
fn usable(grant: &str) -> Option<Grant> {
    Grant::read_unchecked(grant).filter(|grant| PROTOCOLS.contains(&grant.protocol))
}
