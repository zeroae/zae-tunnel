//! The session layer: AWS's Session Manager protocol, as AWS's own client and
//! agent speak it, in the client's role and the agent's.
//!
//! A [`Session`] does no I/O (ADR 0004). Its driver gives it the time with every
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
//! comes, with no handshake to make again.
//!
//! Every buffer is bounded. A write takes what fits. An end that says with
//! [`Input::Reading`] that it does not read makes the other end stop: what there
//! is no room for is not acknowledged, and the other end sends it again.

mod error;
mod id;
mod json;
mod message;
pub mod plain;
mod receiving;
mod sending;

use std::{
    collections::{BTreeMap, VecDeque},
    num::NonZeroU16,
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
use message::{Message, Received, payload};
use receiving::{EARLY, Receiving, Unread};
use sending::Sending;

/// The bytes at which a handshake's message that is not whole is too long.
const HANDSHAKE: usize = 16 * 1024;

/// The bytes of a message that is longer than any: AWS's service carries none of
/// 64 KiB.
const LONG: usize = 128 * 1024;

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
        /// The id AWS gave the box.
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
}

impl Default for Settings {
    /// What AWS's client and agent do, which is what suits a plain session.
    fn default() -> Settings {
        Settings {
            message_size: const { NonZeroU16::new(1024).unwrap() },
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
    /// Bytes to carry to the other end.
    Write(&'a [u8]),
    /// Whether to put out the bytes that come in, until it is said again. A session
    /// begins with it on. What comes in while it is off waits, as far as there is
    /// room, and comes out when the session ends if not before.
    Reading(bool),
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
    /// What came in of a handshake's message that is not whole.
    partial: Vec<u8>,
    /// The version the agent said it has, in the client's role.
    peer_version: Option<String>,
    sending: Sending,
    /// A write was not taken whole, and nothing said since that more can be.
    cut_short: bool,
    receiving: Receiving,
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
            partial: Vec::new(),
            peer_version: None,
            sending: Sending::new(settings.message_size, early),
            cut_short: false,
            settings,
            receiving: Receiving::default(),
            reading: true,
            flags: false,
            forwards,
            out: VecDeque::new(),
            ended: None,
        }
    }

    /// The id of this end, which the first frame of each connection carries. An
    /// agent's driver asks the service for the channel with it.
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
            Input::Message(bytes) => self.received(bytes),
            Input::Write(bytes) => return self.write(bytes),
            Input::Reading(reading) => self.reading = reading,
        }
        0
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
        if let Some(message) = self.sending.transmit(self.clock.elapsed()) {
            return Next::Output(Output::Send(Frame::Binary(message)));
        }
        let next = [self.deadline(), self.sending.due()];
        let next = next.into_iter().flatten().min();
        Next::Output(Output::Wait(next.map(|at| self.clock.when(at))))
    }

    /// When the handshake has to be complete, by the time that has passed.
    fn deadline(&self) -> Option<u64> {
        if self.phase != Phase::Handshake {
            return None;
        }
        let timeout = u64::try_from(self.settings.handshake_timeout.as_millis());
        Some(self.began?.saturating_add(timeout.unwrap_or(u64::MAX)))
    }

    /// Does what is due at a time.
    fn pass(&mut self, now: UnixMillis) {
        self.clock.set(now);
        let deadline = self.deadline();
        if deadline.is_some_and(|deadline| deadline <= self.clock.elapsed()) {
            self.end(Error::HandshakeTimedOut);
        }
    }

    fn write(&mut self, bytes: &[u8]) -> usize {
        if self.phase != Phase::Open {
            return 0;
        }
        let mut taken = 0;
        for piece in bytes.chunks(self.settings.message_size.get().into()) {
            if !self.sending.has_room() {
                self.cut_short = true;
                break;
            }
            self.send_stream(payload::OUTPUT, piece);
            taken += piece.len();
        }
        taken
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
        // What was for the last connection is not for this one, whose first frame
        // has to be this. A message whose acknowledgement goes here comes again.
        self.out.retain(|output| !matches!(output, Output::Send(_)));
        self.out.push_back(Output::Send(Frame::Text(open)));
        self.sending.pause(false);
        self.sending.heard(self.clock.elapsed());
        if self.began.is_none() {
            self.began = Some(self.clock.elapsed());
            self.begin();
        }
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
            message::PAUSE_PUBLICATION => return self.sending.pause(true),
            message::START_PUBLICATION => {
                self.sending.heard(self.clock.elapsed());
                return self.sending.pause(false);
            }
            message::ACKNOWLEDGE => {
                self.sending.pause(false);
                return self.acknowledged(&message.payload);
            }
            kind if kind == self.receives() => self.sending.pause(false),
            _ => return,
        }
        let acknowledge = self.acknowledge(&message);
        // What is not acknowledged is sent again, when there may be room for it.
        if self.out.len() >= WAITING || !self.receiving.push(message) {
            return;
        }
        self.send_alone(message::ACKNOWLEDGE, &acknowledge);
        while let Some(message) = self.receiving.next() {
            self.take(message);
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
        if self.cut_short && self.sending.has_room() {
            self.cut_short = false;
            self.out.push_back(Output::Event(Event::Writable));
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
                while let Some(message) = self.sending.transmit(now) {
                    self.out.push_back(Output::Send(Frame::Binary(message)));
                }
                self.end(Error::HandshakeFailed(reason));
            }
            None => self.peer_version = Some(request.agent_version),
        }
    }

    fn end(&mut self, error: Error) {
        self.phase = Phase::Ended;
        self.receiving.close();
        self.sending.clear();
        self.ended = Some(error);
    }

    /// What acknowledges a message.
    fn acknowledge(&self, message: &Received) -> String {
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
