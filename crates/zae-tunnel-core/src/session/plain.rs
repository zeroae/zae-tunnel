//! A plain session: app connections through a [`Session`] with no tunnel layer,
//! as AWS's own client and agent carry them, in either role.
//!
//! A [`PlainSession`] is driven as a [`Session`] is, with streams in place of its
//! one stream of bytes. The client opens each with [`PlainSession::open`], and the
//! agent is told of it with [`Event::Opened`]:
//!
//! ```
//! # use std::collections::BTreeMap;
//! use zae_tunnel_core::{
//!     UnixMillis,
//!     session::{
//!         Frame,
//!         plain::{Event, Output, PlainSession, StreamId},
//!     },
//! };
//!
//! /// Takes all that comes out, and says when to come back.
//! fn take(
//!     session: &mut PlainSession<impl FnMut(&mut [u8])>,
//!     now: UnixMillis,
//!     socket: &mut Vec<Frame>,
//!     apps: &mut BTreeMap<StreamId, Vec<u8>>,
//! ) -> Option<UnixMillis> {
//!     loop {
//!         match session.poll(now) {
//!             Output::Send(frame) => socket.push(frame),
//!             Output::Event(Event::Open { .. }) => println!("a client opens streams now"),
//!             Output::Event(Event::Opened(stream)) => {
//!                 apps.insert(stream, Vec::new());
//!             }
//!             Output::Event(Event::Bytes { stream, bytes }) => {
//!                 apps.entry(stream).or_default().extend_from_slice(&bytes);
//!             }
//!             Output::Event(Event::Writable(_)) => println!("it takes more of a write"),
//!             Output::Event(Event::Closed(stream)) => {
//!                 apps.remove(&stream);
//!             }
//!             Output::Event(Event::Reconnect) => println!("it needs a connection"),
//!             Output::Event(Event::Ended(error)) => println!("{error}"),
//!             Output::Wait(until) => return until,
//!         }
//!     }
//! }
//! # use zae_tunnel_core::session::{Role, Settings, plain::Input};
//! # let version = "1.2.896.0".into();
//! # let random = |bytes: &mut [u8]| bytes.fill(4);
//! # let mut session = PlainSession::new(Role::Client { version }, Settings::default(), random);
//! # let now = UnixMillis::new(1_764_633_600_000).unwrap();
//! # let (mut socket, mut apps) = (Vec::new(), BTreeMap::new());
//! # assert_eq!(session.open(now), None);
//! # session.handle(now, Input::Connected { token: "token" });
//! # assert_eq!(
//! #     take(&mut session, now, &mut socket, &mut apps),
//! #     UnixMillis::new(1_764_633_615_000),
//! # );
//! # assert_eq!(socket.len(), 1);
//! ```
//!
//! The versions in the handshake settle how it carries them. Where both ends are
//! new enough, it is many at once, with smux version 1. Where one is not, it is one
//! and then another. A session whose document is not for forwarding a port carries
//! one, ever.
//!
//! smux is in here and not in the [`Session`], so that a session with the tunnel
//! layer, which has its own streams, cannot reach it.

mod error;
mod single;
mod smux;
mod version;

use std::{collections::VecDeque, num::NonZeroU64, time::Duration};

use bytes::Bytes;

use super::{Frame, Next, Phase, Role, Session, Settings, message::payload};
use crate::UnixMillis;
pub use error::Error;
use single::Single;
use smux::Smux;

/// The flags of a client: it closed its connection, and it is done with the
/// session.
const DISCONNECT: u32 = 1;
const TERMINATE: u32 = 2;

/// How often an end that keeps smux alive sends a frame for it, and how long it
/// waits for any, in milliseconds. They are what AWS's client and agent have.
const KEEP_ALIVE: u64 = 10_000;
const SILENCE: u64 = 30_000;

/// A stream's name, which is not the same at both ends.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct StreamId(u32);

/// What goes in, beside the time.
pub enum Input<'a> {
    /// A WebSocket to the session's stream address is open.
    Connected { token: &'a str },
    /// There is no connection: see [`super::Input::Disconnected`].
    Disconnected,
    /// The session is gone: see [`super::Input::Lost`].
    Lost,
    /// A message came in over the WebSocket, as text or as binary.
    Message(Bytes),
    /// Bytes to carry to the other end of a stream.
    Write { stream: StreamId, bytes: &'a [u8] },
    /// Whether to put out the bytes that come in on a stream, until it is said
    /// again. A stream begins with it on.
    Reading { stream: StreamId, reading: bool },
    /// Closes a stream, at both ends, once what was written has gone out. What was
    /// not read of it is lost.
    Close(StreamId),
    /// How much the session sends from now on: see [`super::Input::RateCap`].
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

/// What became of the session.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Event {
    /// The handshake is complete. It comes once, and first.
    Open {
        /// The version the other end reports, in AWS's numbering.
        peer_version: String,
        /// Whether it carries many streams at once, with smux, or one and then
        /// another.
        multiplexed: bool,
    },
    /// The client opened a stream, for which the agent's driver connects to the
    /// app.
    Opened(StreamId),
    /// The next bytes of a stream.
    Bytes { stream: StreamId, bytes: Bytes },
    /// A stream that did not take all of a write can take more.
    Writable(StreamId),
    /// The other end closed a stream, which is over.
    Closed(StreamId),
    /// Another connection is wanted: see [`super::Event::Reconnect`].
    Reconnect,
    /// The session has ended, and all its streams. Nothing follows.
    Ended(Error),
}

/// Whether what a client says first is a plain session's, once there is enough of it: the
/// head of a smux frame that opens a stream or keeps the session alive. The first message
/// of a client with the tunnel layer is longer than those four bytes can say that one is,
/// as it holds a grant.
pub(crate) fn begins(first: &[u8]) -> Option<bool> {
    smux::begins(first)
}

impl<R: FnMut(&mut [u8])> Session<R> {
    /// Whether an agent's session is multiplexed, if it is a plain one, with a client of
    /// this version.
    pub(crate) fn multiplexes(&self, client_version: &str) -> bool {
        self.forwards && version::client_multiplexes(client_version)
    }
}

enum Streams {
    Smux(Smux),
    Single(Single),
}

/// When an end that keeps smux alive does what, by the time that has passed.
struct KeepAlive {
    send: u64,
    /// The time by which something has to have come in since the last such time.
    silent: u64,
}

/// One plain session.
pub struct PlainSession<R> {
    session: Session<R>,
    streams: Option<Streams>,
    keep_alive: Option<KeepAlive>,
    events: VecDeque<Event>,
    phase: Phase,
    /// Why the session ended, to be put out after all else.
    ended: Option<Error>,
}

impl<R: FnMut(&mut [u8])> PlainSession<R> {
    /// `random` is the source of randomness for as long as the session lives.
    pub fn new(role: Role, settings: Settings, random: R) -> PlainSession<R> {
        PlainSession {
            session: Session {
                flags: true,
                ..Session::new(role, settings, random)
            },
            streams: None,
            keep_alive: None,
            events: VecDeque::new(),
            phase: Phase::Handshake,
            ended: None,
        }
    }

    /// One that went on as it arrived, and whose client reported a version if it is open.
    pub(crate) fn arrived(
        mut session: Session<R>,
        peer_version: Option<String>,
    ) -> PlainSession<R> {
        session.arrived();
        let mut plain = PlainSession {
            session,
            streams: None,
            keep_alive: None,
            events: VecDeque::new(),
            phase: Phase::Handshake,
            ended: None,
        };
        if let Some(peer_version) = peer_version {
            plain.opened(peer_version);
        }
        plain
    }

    /// The id of this end: see [`Session::client_id`].
    pub fn client_id(&self) -> String {
        self.session.client_id()
    }

    /// For how long the other end has not been heard, over whatever connections there
    /// were meanwhile. A client of AWS's that keeps no smux alive says nothing while it
    /// carries nothing, so that what is quiet for long may be there or gone: its agent
    /// cannot tell.
    pub fn unheard(&mut self, now: UnixMillis) -> Duration {
        self.pass(now);
        Duration::from_millis(self.session.unheard())
    }

    /// Opens a stream, which can be written to at once. `None` for an agent's, and
    /// while no more streams may be open. Take all that comes out after it.
    pub fn open(&mut self, now: UnixMillis) -> Option<StreamId> {
        self.pass(now);
        match self.streams.as_mut()? {
            _ if self.phase == Phase::Ended => None,
            Streams::Smux(smux) => smux.open(),
            Streams::Single(single) => single.open(),
        }
    }

    /// The one way in. Says how many of a write's bytes it took: as many as there
    /// is room for. After a write it did not take whole, [`Event::Writable`] says
    /// when it takes more. Take all that comes out after each call.
    pub fn handle(&mut self, now: UnixMillis, input: Input<'_>) -> usize {
        self.pass(now);
        if self.phase == Phase::Ended {
            return 0;
        }
        match input {
            Input::Connected { token } => {
                self.session.handle(now, super::Input::Connected { token });
            }
            Input::Disconnected => {
                self.session.handle(now, super::Input::Disconnected);
            }
            Input::Lost => {
                self.session.handle(now, super::Input::Lost);
            }
            Input::Message(message) => {
                self.session.handle(now, super::Input::Message(message));
            }
            Input::RateCap(cap) => {
                self.session.handle(now, super::Input::RateCap(cap));
            }
            Input::Write { stream, bytes } => return self.write(now, stream, bytes),
            Input::Reading { stream, reading } => match &mut self.streams {
                Some(Streams::Smux(smux)) => smux.reading(stream, reading),
                Some(Streams::Single(single)) => single.reading(stream, reading),
                None => {}
            },
            Input::Close(stream) => match &mut self.streams {
                Some(Streams::Smux(smux)) => smux.close(stream),
                Some(Streams::Single(single)) => single.close(stream),
                None => {}
            },
        }
        0
    }

    fn write(&mut self, now: UnixMillis, stream: StreamId, bytes: &[u8]) -> usize {
        match &mut self.streams {
            Some(Streams::Smux(smux)) => smux.write(stream, bytes),
            Some(Streams::Single(single)) => {
                if !single.writes(stream) {
                    return 0;
                }
                let count = self.session.handle(now, super::Input::Write(bytes));
                if count < bytes.len() {
                    single.cut_short();
                }
                count
            }
            None => 0,
        }
    }

    /// The one way out: call it until it says to wait, and again at the time it
    /// says to wait until.
    pub fn poll(&mut self, now: UnixMillis) -> Output {
        self.pass(now);
        loop {
            self.pump(now);
            if let Some(event) = self.next_event() {
                return Output::Event(event);
            }
            if self.phase == Phase::Ended && self.ended.is_none() {
                return Output::Wait(None);
            }
            match self.session.next(now) {
                Next::Output(super::Output::Send(frame)) => return Output::Send(frame),
                Next::Output(super::Output::Event(event)) => self.take(event),
                Next::Flag(flag) => self.flag(flag),
                Next::Output(super::Output::Wait(until)) => {
                    // Last, so that what is to be sent comes before the end.
                    let ended = self.ended.take().map(Event::Ended);
                    let wait = || Output::Wait(self.until(until));
                    return ended.map_or_else(wait, Output::Event);
                }
            }
        }
    }

    fn next_event(&mut self) -> Option<Event> {
        let event = self.events.pop_front();
        event.or_else(|| match self.streams.as_mut()? {
            Streams::Smux(smux) => smux.next_event(),
            Streams::Single(single) => single.next_event(),
        })
    }

    /// Does what is due at a time.
    fn pass(&mut self, now: UnixMillis) {
        self.session.pass(now);
        let now = self.session.clock.elapsed();
        let (Some(keep_alive), Some(Streams::Smux(smux)), Phase::Open) =
            (&mut self.keep_alive, &mut self.streams, self.phase)
        else {
            return;
        };
        if keep_alive.send <= now {
            keep_alive.send = now.saturating_add(KEEP_ALIVE);
            smux.keep_alive();
        }
        if keep_alive.silent <= now {
            keep_alive.silent = now.saturating_add(SILENCE);
            // What has no room to come in is not silence.
            if !smux.heard() && !smux.is_full() {
                self.end(Error::TimedOut);
            }
        }
    }

    /// When to be called again, where the session has this to say of it.
    fn until(&self, session: Option<UnixMillis>) -> Option<UnixMillis> {
        let own = self.keep_alive.as_ref().map(|keep_alive| {
            let next = keep_alive.send.min(keep_alive.silent);
            self.session.clock.when(next)
        });
        [session, own].into_iter().flatten().min()
    }

    /// Writes to the session what it can take of what is to be sent, and says
    /// whether there is room for what comes in.
    fn pump(&mut self, now: UnixMillis) {
        if self.phase != Phase::Open {
            return;
        }
        let size = self.session.message_size();
        // Under a cap, the frame that goes out is what another stream's waits for.
        let payload = match self.session.is_capped() {
            true => size,
            false => usize::MAX,
        };
        match &mut self.streams {
            Some(Streams::Smux(smux)) => {
                self.session.reading = !smux.is_full();
                while self.session.has_room() {
                    let bytes = smux.transmit(size, payload);
                    if bytes.is_empty() {
                        break;
                    }
                    self.session.handle(now, super::Input::Write(&bytes));
                }
            }
            Some(Streams::Single(single)) => {
                self.session.reading = single.reads();
                if self.session.sending.has_room() && single.disconnects() {
                    let flag = DISCONNECT.to_be_bytes();
                    self.session.send_stream(payload::FLAG, &flag);
                    single.writable();
                }
            }
            None => {}
        }
    }

    fn take(&mut self, event: super::Event) {
        if self.phase == Phase::Ended {
            return;
        }
        match event {
            super::Event::Open { peer_version } => self.opened(peer_version),
            super::Event::Bytes(bytes) => match &mut self.streams {
                Some(Streams::Smux(smux)) => {
                    if let Err(what) = smux.receive(&bytes) {
                        self.end(Error::Violation(what));
                    }
                }
                Some(Streams::Single(single)) => single.receive(bytes),
                None => {}
            },
            super::Event::Writable => {
                if let Some(Streams::Single(single)) = &mut self.streams {
                    single.writable();
                }
            }
            super::Event::Reconnect => self.events.push_back(Event::Reconnect),
            super::Event::Ended(error) => self.end(Error::Session(error)),
        }
    }

    /// Takes a flag, as AWS's agent does. No other end has one that it needs.
    fn flag(&mut self, flag: u32) {
        if matches!(self.session.role, Role::Client { .. }) {
            return;
        }
        match (flag, &mut self.streams) {
            (DISCONNECT, Some(Streams::Single(single))) => single.disconnected(),
            (TERMINATE, _) if self.phase == Phase::Open => self.end(Error::Terminated),
            _ => {}
        }
    }

    /// Settles what the session carries from what the other end said of itself, as
    /// AWS's client and agent do.
    fn opened(&mut self, peer_version: String) {
        self.phase = Phase::Open;
        let (client, multiplexes, keeps_alive) = match self.session.role {
            Role::Client { .. } => (
                true,
                version::agent_multiplexes(&peer_version),
                version::agent_keeps_alive(&peer_version),
            ),
            Role::Agent { .. } => (
                false,
                version::client_multiplexes(&peer_version),
                version::client_keeps_alive(&peer_version),
            ),
        };
        let forwards = self.session.forwards;
        let multiplexed = forwards && multiplexes;
        self.streams = Some(match multiplexed {
            true => Streams::Smux(Smux::new(client)),
            false => Streams::Single(Single::new(client, forwards)),
        });
        let now = self.session.clock.elapsed();
        self.keep_alive = (multiplexed && keeps_alive).then(|| KeepAlive {
            send: now.saturating_add(KEEP_ALIVE),
            silent: now.saturating_add(SILENCE),
        });
        self.events.push_back(Event::Open {
            peer_version,
            multiplexed,
        });
    }

    fn end(&mut self, error: Error) {
        self.phase = Phase::Ended;
        self.session.reading = false;
        self.ended = Some(error);
        self.keep_alive = None;
        if let Some(Streams::Smux(smux)) = &mut self.streams {
            smux.read_all();
        }
    }
}
