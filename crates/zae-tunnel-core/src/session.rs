//! The session layer: AWS's Session Manager protocol, as AWS's own client and
//! agent speak it, in the client's role and the agent's.
//!
//! A [`Session`] does no I/O (ADR-0001-004). Its driver gives it the time with every
//! call, and has one way in and one way out: [`Session::handle`] takes what came
//! in over the WebSocket and what the app wrote, and [`Session::poll`] gives what
//! to send, what happened, and when to call it again. After each `handle`, and at
//! the time it asked for, the driver takes all there is:
//!
//! ```
//! use zae_tunnel_core::{
//!     UnixMillis,
//!     session::{Event, Frame, Output, Session},
//! };
//!
//! /// Takes all that comes out, and says when to come back.
//! fn take(
//!     session: &mut Session<impl FnMut(&mut [u8])>,
//!     now: UnixMillis,
//!     socket: &mut Vec<Frame>,
//!     app: &mut Vec<u8>,
//! ) -> Option<UnixMillis> {
//!     loop {
//!         match session.poll(now) {
//!             Output::Send(frame) => socket.push(frame),
//!             Output::Event(Event::Open { .. }) => println!("it takes writes now"),
//!             Output::Event(Event::Writable) => println!("it takes more of a write"),
//!             Output::Event(Event::Bytes(bytes)) => app.extend_from_slice(&bytes),
//!             Output::Event(Event::Reconnect) => println!("it needs a connection"),
//!             Output::Event(Event::Ended(error)) => println!("{error}"),
//!             Output::Wait(until) => return until,
//!         }
//!     }
//! }
//! # use zae_tunnel_core::session::{Input, Role, Settings};
//! # let version = "1.2.896.0".into();
//! # let random = |bytes: &mut [u8]| bytes.fill(4);
//! # let mut session = Session::new(Role::Client { version }, Settings::default(), random);
//! # let now = UnixMillis::new(1_764_633_600_000).unwrap();
//! # let (mut socket, mut app) = (Vec::new(), Vec::new());
//! # assert_eq!(take(&mut session, now, &mut socket, &mut app), None);
//! # session.handle(now, Input::Connected { token: "token" });
//! # assert_eq!(
//! #     take(&mut session, now, &mut socket, &mut app),
//! #     UnixMillis::new(1_764_633_615_000),
//! # );
//! # assert_eq!(socket.len(), 1);
//! ```
//!
//! It carries an ordered stream of bytes each way, cut into messages as it likes,
//! and a session needs nothing above it.
//! One that carries app connections with nothing of ours above it, as AWS's own
//! ends do, is a [`plain::PlainSession`].
//!
//! Nothing is lost or repeated, whatever becomes of a connection: a message is
//! kept until it is acknowledged, so a driver may drop what it failed to send. All
//! that a session needs to go on is another [`Input::Connected`], however late it
//! comes, with no handshake to make again. The session says when it needs one
//! ([`Event::Reconnect`]): at once when a connection is lost, and then after waits
//! that double from a second to a minute, until the other end is heard. It puts
//! nothing out to send meanwhile.
//!
//! A session that AWS pauses sends nothing. An agent that is
//! not answered on two connections, one after the other, takes it that no client is
//! attached and does the same. It keeps what it has until it hears from a client, or
//! that the session ended.
//!
//! Under a [rate cap](Settings::rate_cap) a write takes what may go out now, and
//! [`Event::Writable`] comes when more may.
//!
//! Every buffer is bounded. A write takes what fits. An end that says with
//! [`Input::Reading`] that it does not read makes the other end stop: what there
//! is no room for is not acknowledged, and the other end sends it again.

mod error;
pub(crate) mod id;
pub(crate) mod json;
mod link;
pub(crate) mod message;
mod pace;
pub mod plain;
mod receiving;
mod refusal;
mod sending;

use std::{
    collections::{BTreeMap, VecDeque},
    num::{NonZeroU16, NonZeroU64},
    time::Duration,
};

use bytes::Bytes;
use serde::de::DeserializeOwned;

use crate::{UnixMillis, clock::Clock};
pub use error::Error;
use id::Id;
use json::{
    Acknowledge, AgentSessionState, HandshakeComplete, HandshakeRequest, HandshakeResponse,
    OpenDataChannel, ProcessedClientAction, ReceivedAcknowledge, ReceivedClose, ReceivedRequest,
    ReceivedResponse, RequestedClientAction, SessionType,
};
use link::Link;
pub use message::Received;
use message::{Message, payload};
use pace::Pace;
/// What a rate cap lets go at once, for a test that derives a least time from it.
pub use pace::{ALLOWANCE, TURNS};
use receiving::{EARLY, Receiving, Unread};
pub use refusal::{Refusal, RefusalFrames, reopening, terminating};
use sending::Sending;

/// The bytes at which a handshake's message that is not whole is too long.
const HANDSHAKE: usize = 16 * 1024;

/// The bytes of a message that is longer than any: AWS's service carries none of
/// 64 KiB.
const LONG: usize = 128 * 1024;

/// How many of a client's first bytes tell what it speaks.
const FIRST: usize = 4;

/// The most that waits to be put out, beside what is written and what is read.
const WAITING: usize = 4096;

/// What a session's document says a port is for, where a client has connections to
/// carry to it.
const FORWARDING: &str = "LocalPortForwarding";

/// How an end did with an action of the handshake.
const SUCCESS: u32 = 1;
const FAILED: u32 = 2;
const UNSUPPORTED: u32 = 3;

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
    },
}

/// What a session does that its driver may change.
#[derive(Clone, Debug)]
pub struct Settings {
    /// The most bytes that one message carries.
    pub message_size: NonZeroU16,
    /// How long a handshake may take, from the time the WebSocket is open.
    pub handshake_timeout: Duration,
    /// How long what was sent may go unanswered, with nothing heard from the other
    /// end, before the connection is dead. With none, only the driver says so.
    pub answer_timeout: Option<Duration>,
    /// The most bytes a second that the session sends of what is written to it, with the
    /// headers of its messages, until [`Input::RateCap`] says otherwise. What is sent
    /// again counts too. The handshake and what acknowledges the other end's messages do
    /// not, and wait for nothing. With no cap nothing is limited.
    pub rate_cap: Option<NonZeroU64>,
}

impl Default for Settings {
    /// What AWS's client and agent do, which is what suits a plain session. AWS's client
    /// never acknowledges some of what it got, so its silence says nothing.
    fn default() -> Settings {
        Settings {
            message_size: const { NonZeroU16::new(1024).unwrap() },
            handshake_timeout: Duration::from_secs(15),
            answer_timeout: None,
            rate_cap: None,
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
    /// Bytes to carry to the other end.
    Write(&'a [u8]),
    /// Whether to put out the bytes that come in, until it is said again. A session
    /// begins with it on. What comes in while it is off waits, as far as there is
    /// room, and comes out when the session ends if not before.
    Reading(bool),
    /// The [rate cap](Settings::rate_cap) from now on. What was taken before goes out.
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
    },
    /// The next bytes the other end wrote.
    Bytes(Bytes),
    /// A session that did not take all of a write can take more.
    Writable,
    /// The connection closed or is dead, and another is wanted now. The driver closes
    /// the WebSocket it has, if it has one, and says nothing of that. It gets a new
    /// stream address and token for the same session and opens a WebSocket to it, and
    /// says what came of it: [`Input::Connected`], [`Input::Disconnected`], after which
    /// this comes again when it is time, or [`Input::Lost`].
    Reconnect,
    /// The session has ended. Nothing follows.
    Ended(Error),
}

/// A message of the WebSocket.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Frame {
    Text(String),
    Binary(Bytes),
}

/// One session.
pub struct Session<R> {
    role: Role,
    settings: Settings,
    random: R,
    client_id: Id,
    clock: Clock,
    /// When the handshake began, by the time that has passed.
    began: Option<u64>,
    phase: Phase,
    link: Link,
    /// What came in of a handshake's message that is not whole.
    partial: Vec<u8>,
    /// The version the agent said it has, in the client's role.
    peer_version: Option<String>,
    sending: Sending,
    pace: Pace,
    /// A write was not taken whole, and nothing said since that more can be.
    cut_short: bool,
    receiving: Receiving,
    /// What acknowledges the message that was taken last.
    acknowledged_last: Option<String>,
    /// Whether the bytes that came in are put out.
    reading: bool,
    /// Whether the flags that came in are, too.
    flags: bool,
    /// Whether the session's document says that the port is for connections that a
    /// client has.
    forwards: bool,
    out: VecDeque<Output>,
    /// Why the session ended, to be put out after all else.
    ended: Option<Error>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    Handshake,
    Open,
    Ended,
}

/// What a client says first.
pub(crate) enum First {
    Flag,
    /// As many bytes as came in, of as many as tell what it speaks.
    Bytes(Vec<u8>),
}

/// What comes out, with what only a plain session has a use for.
enum Next {
    Output(Output),
    /// The other end sent this flag.
    Flag(u32),
}

impl<R: FnMut(&mut [u8])> Session<R> {
    /// `random` is the source of randomness for as long as the session lives.
    pub fn new(role: Role, settings: Settings, mut random: R) -> Session<R> {
        // AWS's agent keeps more of them, and acknowledges what it is sent again.
        let early = match role {
            Role::Client { .. } => None,
            Role::Agent { .. } => Some(EARLY),
        };
        let forwards = match &role {
            Role::Client { .. } => false,
            Role::Agent { properties, .. } => {
                properties.get("type").is_some_and(|it| it == FORWARDING)
            }
        };
        Session {
            role,
            client_id: Id::new(&mut random),
            random,
            clock: Clock::default(),
            began: None,
            phase: Phase::Handshake,
            link: Link::default(),
            partial: Vec::new(),
            peer_version: None,
            sending: Sending::new(settings.message_size, early),
            pace: Pace::new(settings.rate_cap),
            cut_short: false,
            settings,
            receiving: Receiving::default(),
            acknowledged_last: None,
            reading: true,
            flags: false,
            forwards,
            out: VecDeque::new(),
            ended: None,
        }
    }

    /// One of an agent's whose client may speak either, and that reads nothing before that
    /// is known.
    pub(crate) fn arriving(role: Role, settings: Settings, random: R) -> Session<R> {
        Session {
            flags: true,
            reading: false,
            ..Session::new(role, settings, random)
        }
    }

    /// It is known what the client speaks, so what it says is read.
    pub(crate) fn arrived(&mut self) {
        self.reading = true;
    }

    /// Goes on as one with these settings, and that has no use for flags.
    pub(crate) fn settle(&mut self, settings: Settings) {
        self.sending.resize(settings.message_size);
        self.settings = settings;
        self.flags = false;
    }

    /// What the client says first, as far as it came in and while nothing of it is read.
    pub(crate) fn first(&self) -> Option<First> {
        let mut bytes = Vec::new();
        for unread in self.receiving.unread() {
            match unread {
                Unread::Flag(_) if bytes.is_empty() => return Some(First::Flag),
                Unread::Bytes(more) if bytes.len() < FIRST => {
                    bytes.extend(more.iter().take(FIRST - bytes.len()));
                }
                _ => break,
            }
        }
        (!bytes.is_empty()).then_some(First::Bytes(bytes))
    }

    pub(crate) fn random(&mut self) -> &mut R {
        &mut self.random
    }

    /// The id of this end, which the first frame of each connection carries. An
    /// agent's driver asks AWS for the channel with it.
    pub fn client_id(&self) -> String {
        self.client_id.to_string()
    }

    /// The one way in. Says how many of a write's bytes it took: as many as there
    /// is room for, which is none until the handshake is complete. After a write it
    /// did not take whole, [`Event::Writable`] says when it takes more. Take all
    /// that comes out after each call.
    pub fn handle(&mut self, now: UnixMillis, input: Input<'_>) -> usize {
        self.pass(now);
        if self.phase == Phase::Ended {
            return 0;
        }
        match input {
            Input::Connected { token } => self.connected(token),
            Input::Disconnected => self.disconnected(),
            Input::Lost => self.end(Error::Lost),
            Input::Message(bytes) => self.received(bytes),
            Input::Write(bytes) => return self.write(bytes, true),
            Input::Reading(reading) => self.reading = reading,
            Input::RateCap(cap) => self.pace.set(cap, self.clock.elapsed()),
        }
        0
    }

    /// Takes a write as [`Input::Write`] does, of what the cap is not for, or was
    /// [counted](Session::spend) before.
    pub(crate) fn write_uncapped(&mut self, now: UnixMillis, bytes: &[u8]) -> usize {
        self.pass(now);
        self.write(bytes, false)
    }

    /// The one way out: call it until it says to wait, and again at the time it
    /// says to wait until.
    pub fn poll(&mut self, now: UnixMillis) -> Output {
        loop {
            if let Next::Output(output) = self.next(now) {
                return output;
            }
        }
    }

    fn next(&mut self, now: UnixMillis) -> Next {
        self.pass(now);
        if let Some(output) = self.out.pop_front() {
            return Next::Output(output);
        }
        if (self.reading || self.phase == Phase::Ended)
            && let Some(unread) = self.receiving.read()
        {
            return match unread {
                Unread::Bytes(bytes) => Next::Output(Output::Event(Event::Bytes(bytes))),
                Unread::Flag(flag) => Next::Flag(flag),
            };
        }
        if let Some(error) = self.ended.take() {
            return Next::Output(Output::Event(Event::Ended(error)));
        }
        if self.cut_short && self.phase == Phase::Open && self.has_room() {
            self.cut_short = false;
            return Next::Output(Output::Event(Event::Writable));
        }
        let now = self.clock.elapsed();
        if self.silent_at().is_some_and(|at| at <= now) {
            self.silent(now);
        }
        if self.link.ask(now) {
            return Next::Output(Output::Event(Event::Reconnect));
        }
        if self.link.is_up()
            && let Some(message) = self.transmit(now)
        {
            self.link.sent(now);
            return Next::Output(Output::Send(Frame::Binary(message)));
        }
        let resend = self.sending.due().filter(|_| self.link.is_up());
        let paid = self.pace.due(now).filter(|_| self.link.is_up());
        let resend = resend.max(resend.and(paid));
        let next = [
            self.deadline(),
            self.silent_at(),
            self.link.due(),
            resend,
            paid,
        ];
        let next = next.into_iter().flatten().min();
        Next::Output(Output::Wait(next.map(|at| self.clock.when(at))))
    }

    /// For how many milliseconds the other end has been quiet, where it was sent
    /// nothing that it has to answer, and can be sent something.
    pub(crate) fn quiet(&self) -> Option<u64> {
        if self.phase != Phase::Open || self.sending.is_paused() {
            return None;
        }
        Some(self.clock.elapsed().saturating_sub(self.link.quiet()?))
    }

    /// For how many milliseconds the other end has not been heard.
    pub(crate) fn unheard(&self) -> u64 {
        self.clock.elapsed().saturating_sub(self.link.heard_at())
    }

    /// Says again that the last message came in, so that an agent which has stopped
    /// sending hears that the client is there.
    pub(crate) fn acknowledge_again(&mut self) {
        if let Some(last) = self.acknowledged_last.clone() {
            self.acknowledge(&last);
        }
    }

    /// Nothing that was written is to be sent any more.
    pub(crate) fn abandon(&mut self) {
        self.sending.clear();
    }

    /// Whether the other end has all that it was sent.
    pub(crate) fn is_answered(&self) -> bool {
        self.sending.is_empty()
    }

    /// When the handshake has to be complete, by the time that has passed.
    fn deadline(&self) -> Option<u64> {
        if self.phase != Phase::Handshake {
            return None;
        }
        let timeout = millis(self.settings.handshake_timeout);
        Some(self.began?.saturating_add(timeout))
    }

    /// When the other end has been silent for too long, unless it is heard before.
    /// While the handshake lasts, it may not be there yet.
    fn silent_at(&self) -> Option<u64> {
        if self.phase != Phase::Open {
            return None;
        }
        let timeout = millis(self.settings.answer_timeout?);
        // One that follows a dead one is kept until its time to be replaced: it may be
        // the other end that is away.
        let wait = match self.role {
            Role::Client { .. } => self.link.wait().unwrap_or(0),
            Role::Agent { .. } => 0,
        };
        Some(
            self.link
                .owed()?
                .saturating_add(timeout)
                .saturating_add(wait),
        )
    }

    /// The other end has been silent for too long.
    fn silent(&mut self, now: u64) {
        match self.role {
            // A second connection is as quiet as the one before it, so it is the client
            // that is away. What would be sent to it only keeps AWS from ending the
            // session.
            Role::Agent { .. } if self.link.wait().is_some() => self.pause(),
            _ => {
                self.drop_sends();
                self.link.died(now);
            }
        }
    }

    /// Does what is due at a time.
    pub(crate) fn pass(&mut self, now: UnixMillis) {
        self.clock.set(now);
        let deadline = self.deadline();
        if deadline.is_some_and(|deadline| deadline <= self.clock.elapsed()) {
            self.end(Error::HandshakeTimedOut);
        }
    }

    /// Takes as much of the bytes as there is room for, of those that the cap is for or
    /// of others.
    fn write(&mut self, bytes: &[u8], capped: bool) -> usize {
        if self.phase != Phase::Open {
            return 0;
        }
        let mut taken = 0;
        for piece in bytes.chunks(self.message_size()) {
            let room = match capped {
                true => self.has_room(),
                false => self.sending.has_room(),
            };
            if !room {
                self.cut_short = true;
                break;
            }
            self.send_stream(payload::OUTPUT, piece);
            if capped {
                self.spend(piece.len());
            }
            taken += piece.len();
        }
        taken
    }

    /// The most bytes that one message carries now.
    pub(crate) fn message_size(&self) -> usize {
        let size = self.settings.message_size.get();
        let piece = u16::try_from(self.pace.piece()).unwrap_or(u16::MAX);
        size.min(piece).into()
    }

    /// Whether there is room for a message that the cap is for. Under a cap there is
    /// none for what would only wait here, and be ahead of what is not to wait.
    pub(crate) fn has_room(&self) -> bool {
        let now = self.clock.elapsed();
        let goes = !self.is_capped()
            || self.link.is_up()
                && !self.sending.is_paused()
                && self.pace.due(now).is_none()
                && self.sending.due().is_none_or(|due| due > now);
        goes && self.sending.has_room()
    }

    pub(crate) fn is_capped(&self) -> bool {
        self.pace.is_capped()
    }

    /// The cap counts a message of this payload.
    pub(crate) fn spend(&mut self, payload: usize) {
        let now = self.clock.elapsed();
        self.pace.spend(message::HEADER + payload, now);
    }

    /// The message to send now. One that is sent again waits for the cap.
    fn transmit(&mut self, now: u64) -> Option<Bytes> {
        let again = self.pace.due(now).is_none();
        let (message, again) = self.sending.transmit(now, again)?;
        if again {
            self.pace.spend(message.len(), now);
        }
        Some(message)
    }

    fn connected(&mut self, token: &str) {
        let (client_instance_id, client_version) = match &self.role {
            Role::Client { version } => (None, Some(version.as_str())),
            Role::Agent { instance_id, .. } => (Some(instance_id.as_str()), None),
        };
        let open = json::write(&OpenDataChannel {
            message_schema_version: "1.0",
            request_id: Id::new(&mut self.random).to_string(),
            token_value: token,
            client_instance_id,
            client_id: self.client_id.to_string(),
            client_version,
        });
        // The first frame of a connection has to be this.
        self.drop_sends();
        self.link.connected(self.clock.elapsed());
        self.out.push_back(Output::Send(Frame::Text(open)));
        self.sending.pause(false);
        self.sending.heard(self.clock.elapsed());
        if self.began.is_none() {
            self.began = Some(self.clock.elapsed());
            self.begin();
        }
    }

    fn disconnected(&mut self) {
        self.drop_sends();
        self.link.lost(self.clock.elapsed());
    }

    /// What was for the last connection is not for the next. A message whose
    /// acknowledgement goes here comes again.
    fn drop_sends(&mut self) {
        self.out.retain(|output| !matches!(output, Output::Send(_)));
    }

    /// Begins the handshake, which is the agent's to begin.
    fn begin(&mut self) {
        let Role::Agent {
            version,
            session_id,
            properties,
            ..
        } = &self.role
        else {
            return;
        };
        let state = json::write(&AgentSessionState {
            schema_version: 1,
            session_state: "Connected",
            session_id,
        });
        let request = json::write(&HandshakeRequest {
            agent_version: version,
            requested_client_actions: [RequestedClientAction {
                action_type: "SessionType",
                action_parameters: SessionType {
                    session_type: "Port",
                    properties,
                },
            }],
        });
        self.send_alone(message::AGENT_SESSION_STATE, &state);
        self.send_stream(payload::HANDSHAKE_REQUEST, request.as_bytes());
    }

    fn received(&mut self, bytes: Bytes) {
        if bytes.len() >= LONG {
            return;
        }
        let Some(message) = Received::decode(bytes) else {
            return;
        };
        match message.kind() {
            message::CHANNEL_CLOSED => {
                let close: ReceivedClose =
                    serde_json::from_slice(&message.payload).unwrap_or_default();
                return self.end(Error::ChannelClosed(close.output));
            }
            message::PAUSE_PUBLICATION => return self.pause(),
            message::START_PUBLICATION => {
                self.sending.heard(self.clock.elapsed());
                return self.sending.pause(false);
            }
            message::ACKNOWLEDGE => {
                self.acknowledged(&message.payload);
                return self.heard();
            }
            kind if kind == self.receives() => self.heard(),
            _ => return,
        }
        let acknowledge = self.acknowledgement(&message);
        if self.out.len() >= WAITING {
            return;
        }
        if !self.receiving.push(message) {
            // It is sent again, when there may be room for it. An end that does not
            // read says that it is there: it answers as if what it took last had
            // come again.
            if !self.reading {
                self.acknowledge_again();
            }
            return;
        }
        self.acknowledge(&acknowledge);
        self.acknowledged_last = Some(acknowledge);
        while let Some(message) = self.receiving.next() {
            self.take(message);
        }
    }

    /// Nothing is to be sent for now.
    fn pause(&mut self) {
        self.link.paused();
        self.sending.pause(true);
    }

    /// The other end is there.
    fn heard(&mut self) {
        self.sending.pause(false);
        let now = self.clock.elapsed();
        self.link.heard(now, self.sending.is_waiting());
    }

    /// Sends what acknowledges a message.
    fn acknowledge(&mut self, acknowledge: &str) {
        // The message comes again, where there is a connection for the answer.
        if self.link.is_up() {
            self.send_alone(message::ACKNOWLEDGE, acknowledge);
        }
    }

    fn acknowledged(&mut self, payload: &[u8]) {
        let Ok(acknowledge) = serde_json::from_slice::<ReceivedAcknowledge>(payload) else {
            return;
        };
        if acknowledge.kind == self.sends() {
            let now = self.clock.elapsed();
            self.sending.acknowledged(acknowledge.sequence, now);
        }
    }

    /// Takes the next message of the stream.
    fn take(&mut self, message: Received) {
        match (&self.phase, message.payload_type(), &self.role) {
            (Phase::Open, payload::OUTPUT, _) => {
                self.receiving.keep(message);
            }
            (Phase::Open, payload::FLAG, _) if self.flags && message.flag().is_some() => {
                self.receiving.keep(message);
            }
            (Phase::Handshake, payload::HANDSHAKE_REQUEST, Role::Client { .. }) => {
                if let Some(request) = self.whole(&message.payload) {
                    self.respond(request);
                }
            }
            (Phase::Handshake, payload::HANDSHAKE_RESPONSE, Role::Agent { .. }) => {
                if let Some(response) = self.whole(&message.payload) {
                    self.complete(response);
                }
            }
            (Phase::Handshake, payload::HANDSHAKE_COMPLETE, Role::Client { .. }) => {
                match self.peer_version.take() {
                    Some(peer_version) => self.opened(peer_version),
                    None => self.end(Error::HandshakeFailed("complete before it began".into())),
                }
            }
            // AWS's agent passes over anything else too, and over bytes that
            // come before the handshake is complete.
            _ => {}
        }
    }

    /// A handshake's message, once it is whole: AWS's client and agent send it in
    /// one message however long it is, and nothing says that every end does.
    fn whole<T: DeserializeOwned>(&mut self, piece: &[u8]) -> Option<T> {
        self.partial.extend_from_slice(piece);
        match serde_json::from_slice(&self.partial) {
            Ok(whole) => {
                self.partial.clear();
                Some(whole)
            }
            Err(error) if error.is_eof() && self.partial.len() < HANDSHAKE => None,
            Err(error) => {
                let reason = match error.is_eof() {
                    true => "a message that is too long",
                    false => "a message that cannot be read",
                };
                self.end(Error::HandshakeFailed(reason.into()));
                None
            }
        }
    }

    fn complete(&mut self, response: ReceivedResponse) {
        let mut results = response.processed_client_actions.into_iter();
        if let Some(refused) = results.find(|result| result.action_status != SUCCESS) {
            return self.end(Error::HandshakeFailed(refused.error));
        }
        let millis = self.clock.elapsed() - self.began.unwrap_or_default();
        let complete = json::write(&HandshakeComplete {
            handshake_time_to_complete: millis.saturating_mul(1_000_000),
            customer_message: "",
        });
        self.send_stream(payload::HANDSHAKE_COMPLETE, complete.as_bytes());
        self.opened(response.client_version);
    }

    fn opened(&mut self, peer_version: String) {
        self.phase = Phase::Open;
        let open = Event::Open { peer_version };
        self.out.push_back(Output::Event(open));
    }

    fn respond(&mut self, request: ReceivedRequest) {
        let Role::Client { version } = &self.role else {
            return;
        };
        let mut errors = Vec::new();
        let mut results = Vec::new();
        for action in request.requested_client_actions {
            let refused = action.refused();
            self.forwards |= action.port_type() == Some(FORWARDING);
            errors.extend(refused.clone());
            let (action_status, error) = match refused {
                None => (SUCCESS, String::new()),
                Some(reason) if action.is_session_type() => {
                    let error = format!("Failed to process action SessionType: {reason}");
                    (FAILED, error)
                }
                Some(reason) => (UNSUPPORTED, reason),
            };
            results.push(ProcessedClientAction {
                action_type: action.action_type,
                action_status,
                action_result: (),
                error,
            });
        }
        let refused = match &errors[..] {
            [] if results.is_empty() => Some("no session type".into()),
            errors => errors.first().cloned(),
        };
        let response = json::write(&HandshakeResponse {
            client_version: version,
            processed_client_actions: results,
            errors: (!errors.is_empty()).then_some(errors),
        });
        self.send_stream(payload::HANDSHAKE_RESPONSE, response.as_bytes());
        match refused {
            Some(reason) => {
                // The end of the session would keep the answer back.
                let now = self.clock.elapsed();
                while let Some((message, _)) = self.sending.transmit(now, true) {
                    self.out.push_back(Output::Send(Frame::Binary(message)));
                }
                self.end(Error::HandshakeFailed(reason));
            }
            None => self.peer_version = Some(request.agent_version),
        }
    }

    fn end(&mut self, error: Error) {
        self.phase = Phase::Ended;
        self.link = Link::default();
        self.receiving.close();
        self.sending.clear();
        self.ended = Some(error);
    }

    /// What acknowledges a message.
    fn acknowledgement(&self, message: &Received) -> String {
        json::write(&Acknowledge {
            kind: message.kind(),
            id: message.id().to_string(),
            sequence: message.sequence(),
            sequential: true,
        })
    }

    /// The kind of message that is the stream this end sends.
    fn sends(&self) -> &'static str {
        match self.role {
            Role::Client { .. } => message::INPUT_STREAM_DATA,
            Role::Agent { .. } => message::OUTPUT_STREAM_DATA,
        }
    }

    /// The kind of message that is the stream this end receives.
    fn receives(&self) -> &'static str {
        match self.role {
            Role::Client { .. } => message::OUTPUT_STREAM_DATA,
            Role::Agent { .. } => message::INPUT_STREAM_DATA,
        }
    }

    /// Sends a message that is in no stream.
    fn send_alone(&mut self, kind: &'static str, payload: &str) {
        let message = Message {
            kind,
            date: self.clock.date(),
            sequence: 0,
            flags: message::ALONE,
            id: Id::new(&mut self.random),
            payload_type: payload::NONE,
            payload: payload.as_bytes(),
        };
        let frame = Frame::Binary(message.encode());
        self.out.push_back(Output::Send(frame));
    }

    /// Sends the next message of the stream.
    fn send_stream(&mut self, payload_type: u32, payload: &[u8]) {
        let sequence = self.sending.next();
        let message = Message {
            kind: self.sends(),
            date: self.clock.date(),
            sequence,
            // AWS's agent marks its first message, and AWS's client does not.
            flags: match self.role {
                Role::Agent { .. } if sequence == 0 => message::FIRST,
                _ => 0,
            },
            id: Id::new(&mut self.random),
            payload_type,
            payload,
        };
        self.sending.push(message.encode());
    }
}

/// How many milliseconds a time is.
fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}
