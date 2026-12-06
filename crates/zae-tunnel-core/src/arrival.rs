//! An agent's session whose client may speak either: the tunnel layer, or no layer at
//! all, as AWS's own client does. What the client says first tells which.
//!
//! It is for a session that the device lets in without the tunnel layer. Any other is a
//! [`Tunnel`] from its start, which takes nothing from a client that has no grant.
//!
//! An [`Arrival`] is driven as a [`Session`](crate::session::Session) is, until
//! [`Event::Speaks`]. It then becomes the core of what the client speaks, which is driven
//! from there on over the same connection, and has all that came in:
//!
//! ```
//! use zae_tunnel_core::{
//!     UnixMillis,
//!     arrival::{Arrival, Event, Output, Speaks},
//!     session::{Frame, plain::PlainSession},
//!     tunnel::{Role, Settings, Tunnel},
//! };
//!
//! enum Core<R> {
//!     Plain(PlainSession<R>),
//!     Tunnel(Tunnel<R>),
//! }
//!
//! /// Takes all that comes out, and gives the core once it is known which.
//! fn take<R: FnMut(&mut [u8])>(
//!     mut arrival: Arrival<R>,
//!     role: impl FnOnce() -> Role,
//!     now: UnixMillis,
//!     socket: &mut Vec<Frame>,
//! ) -> Result<Core<R>, Arrival<R>> {
//!     loop {
//!         match arrival.poll(now) {
//!             Output::Send(frame) => socket.push(frame),
//!             Output::Event(Event::Speaks(Speaks::Plain)) => {
//!                 return Ok(Core::Plain(arrival.into_plain()));
//!             }
//!             Output::Event(Event::Speaks(Speaks::Tunnel)) => {
//!                 let settings = Settings::default();
//!                 return Ok(Core::Tunnel(arrival.into_tunnel(now, role(), settings)));
//!             }
//!             Output::Event(Event::Reconnect) => println!("it needs a connection"),
//!             Output::Event(Event::Ended(error)) => println!("{error}"),
//!             Output::Wait(_) => return Err(arrival),
//!         }
//!     }
//! }
//! ```
//!
//! AWS's client opens its first stream when an app connects to it, so it may say nothing
//! for long. Nothing here ends a session for that: [`Arrival::unheard`] says how long it
//! has been, and its driver decides when that is too long.

use std::time::Duration;

use bytes::Bytes;

use crate::{
    UnixMillis,
    session::{self, Frame, Session, plain, plain::PlainSession},
    tunnel::{Role, Settings, Tunnel},
};

/// What a client speaks inside a session.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Speaks {
    /// Nothing of ours: it carries an app's bytes as AWS's client does.
    Plain,
    /// The tunnel layer, or nothing that can be read, which the tunnel layer refuses.
    Tunnel,
}

/// What goes in, beside the time.
pub enum Input<'a> {
    /// A WebSocket to the session's stream address is open.
    Connected { token: &'a str },
    /// There is no connection: see [`session::Input::Disconnected`].
    Disconnected,
    /// The session is gone: see [`session::Input::Lost`].
    Lost,
    /// A message came in over the WebSocket, as text or as binary.
    Message(Bytes),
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
    /// It is known what the client speaks. It comes once.
    Speaks(Speaks),
    /// Another connection is wanted: see [`session::Event::Reconnect`].
    Reconnect,
    /// The session has ended. Nothing follows.
    Ended(session::Error),
}

/// One session, before it is known what its client speaks.
pub struct Arrival<R> {
    session: Session<R>,
    /// The version that the client reports, once the session is open.
    peer_version: Option<String>,
    told: bool,
}

impl<R: FnMut(&mut [u8])> Arrival<R> {
    /// The settings are the ones of a plain session. `random` is the source of randomness
    /// for as long as the session lives.
    pub fn new(role: session::Role, settings: session::Settings, random: R) -> Arrival<R> {
        Arrival {
            session: Session::arriving(role, settings, random),
            peer_version: None,
            told: false,
        }
    }

    /// The id of this end: see [`Session::client_id`].
    pub fn client_id(&self) -> String {
        self.session.client_id()
    }

    /// For how long the client has not been heard, over whatever connections there were
    /// meanwhile. Nothing says that a client is there before it speaks.
    pub fn unheard(&mut self, now: UnixMillis) -> Duration {
        self.session.pass(now);
        Duration::from_millis(self.session.unheard())
    }

    /// The one way in. Take all that comes out after each call.
    pub fn handle(&mut self, now: UnixMillis, input: Input<'_>) {
        let input = match input {
            Input::Connected { token } => session::Input::Connected { token },
            Input::Disconnected => session::Input::Disconnected,
            Input::Lost => session::Input::Lost,
            Input::Message(message) => session::Input::Message(message),
        };
        self.session.handle(now, input);
    }

    /// The one way out: call it until it says to wait, and again at the time it says to
    /// wait until.
    pub fn poll(&mut self, now: UnixMillis) -> Output {
        loop {
            match self.session.poll(now) {
                session::Output::Send(frame) => return Output::Send(frame),
                session::Output::Event(session::Event::Open { peer_version }) => {
                    self.peer_version = Some(peer_version);
                }
                session::Output::Event(session::Event::Reconnect) => {
                    return Output::Event(Event::Reconnect);
                }
                session::Output::Event(session::Event::Ended(error)) => {
                    return Output::Event(Event::Ended(error));
                }
                // Nothing is written, and what comes in is not read here.
                session::Output::Event(_) => {}
                session::Output::Wait(until) => {
                    return match self.speaks().filter(|_| !self.told) {
                        Some(speaks) => {
                            self.told = true;
                            Output::Event(Event::Speaks(speaks))
                        }
                        None => Output::Wait(until),
                    };
                }
            }
        }
    }

    /// What the client speaks, as far as that is known.
    fn speaks(&self) -> Option<Speaks> {
        let version = self.peer_version.as_ref()?;
        // A client of ours multiplexes, and so does each that the broker starts a session
        // for. In a session that does not, the app may speak first.
        if !self.session.multiplexes(version) {
            return Some(Speaks::Plain);
        }
        match self.session.first()? {
            session::First::Flag => Some(Speaks::Plain),
            session::First::Bytes(bytes) => match plain::begins(&bytes)? {
                true => Some(Speaks::Plain),
                false => Some(Speaks::Tunnel),
            },
        }
    }

    /// Goes on with no tunnel layer.
    pub fn into_plain(self) -> PlainSession<R> {
        PlainSession::arrived(self.session, self.peer_version)
    }

    /// Goes on with the tunnel layer, which refuses a client that speaks none. The role is
    /// the one that a [`Tunnel`] of the same session has from its start.
    pub fn into_tunnel(self, now: UnixMillis, role: Role, settings: Settings) -> Tunnel<R> {
        Tunnel::arrived(now, self.session, role, settings, self.peer_version)
    }
}
