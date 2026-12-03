use std::{collections::VecDeque, mem};

use bytes::{Buf, BytesMut};
use http::Request;

use crate::{
    BUFFER, Error,
    frame::{self, Header},
    handshake::{self, Handshake},
    head,
    input::Input,
};

/// The most of a message that goes out in one frame. A longer message goes out
/// in fragments, so that it is framed as it is sent.
const FRAGMENT: usize = 64 * 1024;

/// The longest message that may come in, which is held until it is whole.
const MAX_MESSAGE: usize = 64 * 1024 * 1024;

const NOT_OPEN: Error = Error::Invalid("a WebSocket that is not open");

/// A whole message.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Message {
    Text(String),
    Binary(Vec<u8>),
}

/// Why a message was not taken.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SendError {
    /// What waits to go out leaves no room. Here is the message back.
    Full(Message),
    /// The WebSocket is not open.
    NotOpen,
}

/// What came in.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WebSocketEvent {
    /// The WebSocket is open. It comes once, and first.
    Open { protocol: Option<String> },
    /// The peer sent a message.
    Message(Message),
    /// The peer answered a ping.
    Pong(Vec<u8>),
    /// The peer closed the WebSocket, with a code and a reason if it gave them.
    /// Nothing follows.
    Closed { code: Option<u16>, reason: String },
}

/// A WebSocket over a stream of its own, in the client's role.
pub struct WebSocket<R> {
    out: BytesMut,
    input: Input,
    /// How many bytes the stream has taken.
    sent: u64,
    /// The frames of messages in `out`: the count of bytes taken that ends each,
    /// and its payload's length.
    unsent: VecDeque<(u64, usize)>,
    /// The message that is going out.
    sending: Option<Sending>,
    /// How many bytes of messages will never go out.
    dropped: usize,
    /// The payload of a ping that has not gone out.
    ping: Option<Vec<u8>>,
    /// The payload of a pong that has not gone out.
    pong: Option<Vec<u8>>,
    closing: Closing,
    /// What is here of the message the peer is sending.
    message: Vec<u8>,
    message_opcode: u8,
    /// A fragment came, and its message's last has not.
    in_message: bool,
    stream_ended: bool,
    incoming: Incoming,
    failed: Option<Error>,
    random: R,
}

/// A message of which some has gone out.
struct Sending {
    /// The next frame's.
    opcode: u8,
    payload: Vec<u8>,
    sent: usize,
}

impl Sending {
    fn new(opcode: u8, payload: Vec<u8>) -> Sending {
        Sending {
            opcode,
            payload,
            sent: 0,
        }
    }
}

/// What is next from the peer.
enum Incoming {
    Handshake(Handshake),
    /// The header of a frame.
    Header,
    /// The payload of a ping, a pong or a close.
    Control(Header),
    /// This many bytes to the end of a message's frame.
    Payload(Header, u64),
    Closed,
}

/// Whether this end closes.
#[derive(PartialEq)]
enum Closing {
    No,
    /// A close with this payload has not gone out.
    Waits(Vec<u8>),
    Sent,
}

impl<R: FnMut(&mut [u8])> WebSocket<R> {
    /// Asks for a WebSocket, with the subprotocols the app speaks. `random` fills
    /// a buffer with randomness fit for cryptography.
    pub fn new(request: &Request<()>, protocols: &[&str], mut random: R) -> Result<Self, Error> {
        let (head, handshake) = handshake::write(request, protocols, &mut random)?;
        Ok(WebSocket {
            out: head.as_slice().into(),
            input: Input::default(),
            sent: 0,
            unsent: VecDeque::new(),
            sending: None,
            dropped: 0,
            ping: None,
            pong: None,
            closing: Closing::No,
            message: Vec::new(),
            message_opcode: 0,
            in_message: false,
            stream_ended: false,
            incoming: Incoming::Handshake(handshake),
            failed: None,
            random,
        })
    }

    /// The bytes to write to the stream.
    pub fn to_send(&self) -> &[u8] {
        // What is left stays here, since a write of it may be under way.
        if self.is_cut_off() { &[] } else { &self.out }
    }

    /// The stream took this many of the bytes to send.
    pub fn sent(&mut self, count: usize) {
        self.out.advance(count);
        self.sent += count as u64;
        while let Some((end, _)) = self.unsent.front()
            && *end <= self.sent
        {
            self.unsent.pop_front();
        }
        self.fill();
    }

    /// Takes what fits of the bytes read from the stream and says how much that
    /// was. Once the WebSocket has closed or failed it takes all of them, so that
    /// a peer that waits to be read does not hold up what this end still sends.
    pub fn receive(&mut self, bytes: &[u8]) -> usize {
        if matches!(self.incoming, Incoming::Closed) || self.failed.is_some() {
            return bytes.len();
        }
        self.input.receive(bytes)
    }

    /// Takes a whole message to send, while what waits leaves room for it.
    pub fn send(&mut self, message: Message) -> Result<(), SendError> {
        if !self.is_open() {
            return Err(SendError::NotOpen);
        }
        if self.sending.is_some() {
            return Err(SendError::Full(message));
        }
        self.sending = Some(match message {
            Message::Text(text) => Sending::new(frame::TEXT, text.into_bytes()),
            Message::Binary(bytes) => Sending::new(frame::BINARY, bytes),
        });
        self.fill();
        Ok(())
    }

    /// How many bytes of messages were taken and have not all gone out, as a
    /// browser's `bufferedAmount` counts them: an end drops bytes, and they still
    /// count.
    pub fn buffered_amount(&self) -> usize {
        let framed: usize = self.unsent.iter().map(|(_, payload)| payload).sum();
        framed + self.dropped + self.unframed()
    }

    fn unframed(&self) -> usize {
        let sending = self.sending.as_ref();
        sending.map_or(0, |sending| sending.payload.len() - sending.sent)
    }

    /// Asks the peer for a pong with this payload, of at most 125 bytes. It takes
    /// the place of a ping that has not gone out yet.
    pub fn ping(&mut self, payload: &[u8]) -> Result<(), Error> {
        if !self.is_open() {
            return Err(NOT_OPEN);
        }
        if payload.len() > frame::MAX_CONTROL {
            return Err(Error::Invalid("a ping of more than 125 bytes"));
        }
        self.ping = Some(payload.to_vec());
        self.fill();
        Ok(())
    }

    /// Closes the WebSocket, with a code and a reason or none, once the message
    /// that is going out has gone. Messages may come in until the peer closes it
    /// too, for which nothing here sets a time.
    pub fn close(&mut self, close: Option<(u16, &str)>) -> Result<(), Error> {
        if !self.is_open() {
            return Err(NOT_OPEN);
        }
        let payload = match close {
            None => Vec::new(),
            Some((code, _)) if !frame::is_close_code(code) => {
                return Err(Error::Invalid("a code that closes no WebSocket"));
            }
            Some((code, reason)) => [&code.to_be_bytes(), reason.as_bytes()].concat(),
        };
        if payload.len() > frame::MAX_CONTROL {
            return Err(Error::Invalid("a reason of more than 123 bytes"));
        }
        self.closing = Closing::Waits(payload);
        self.fill();
        Ok(())
    }

    /// Whether nothing more comes in or goes out, so that the stream may be
    /// closed.
    pub fn is_finished(&self) -> bool {
        let closed = matches!(self.incoming, Incoming::Closed) && self.closing == Closing::Sent;
        (closed || self.failed.is_some()) && self.to_send().is_empty()
    }

    fn is_cut_off(&self) -> bool {
        self.failed == Some(Error::Ended)
    }

    fn is_open(&self) -> bool {
        let opened = !matches!(self.incoming, Incoming::Handshake(_) | Incoming::Closed);
        opened && self.closing == Closing::No && self.failed.is_none()
    }

    /// Sends a close as soon as there is room, and nothing before it.
    fn close_now(&mut self, payload: Vec<u8>) {
        if self.closing != Closing::Sent {
            self.drop_waiting();
            self.closing = Closing::Waits(payload);
            self.fill();
        }
    }

    fn drop_waiting(&mut self) {
        self.dropped += self.unframed();
        self.sending = None;
        self.ping = None;
        self.pong = None;
    }

    /// Frames what waits, as far as there is room. A ping or a pong goes out
    /// between the fragments of a message.
    fn fill(&mut self) {
        while self.out.len() < BUFFER && self.closing != Closing::Sent {
            if let Some(payload) = self.pong.take() {
                self.frame(frame::FINAL | frame::PONG, &payload);
            } else if let Some(payload) = self.ping.take() {
                self.frame(frame::FINAL | frame::PING, &payload);
            } else if let Some(mut sending) = self.sending.take() {
                let end = sending.payload.len().min(sending.sent + FRAGMENT);
                let last = end == sending.payload.len();
                let first = sending.opcode | if last { frame::FINAL } else { 0 };
                self.frame(first, &sending.payload[sending.sent..end]);
                if !last {
                    sending.opcode = frame::CONTINUATION;
                    sending.sent = end;
                    self.sending = Some(sending);
                }
            } else if let Closing::Waits(payload) = &mut self.closing {
                let payload = mem::take(payload);
                self.frame(frame::FINAL | frame::CLOSE, &payload);
                self.closing = Closing::Sent;
            } else {
                return;
            }
        }
    }

    fn frame(&mut self, first: u8, payload: &[u8]) {
        let mut mask = [0; 4];
        (self.random)(&mut mask);
        frame::write(&mut self.out, first, payload, mask);
        if first & frame::CLOSE == 0 {
            let end = self.sent + self.out.len() as u64;
            self.unsent.push_back((end, payload.len()));
        }
    }

    /// The stream has ended.
    pub fn receive_end(&mut self) {
        self.stream_ended = true;
    }

    /// The next thing that came in, or `None` until more is received. An error
    /// stays. The peer is told of one that it caused, so what waits is sent
    /// before the stream is closed.
    pub fn next_event(&mut self) -> Result<Option<WebSocketEvent>, Error> {
        if let Some(error) = &self.failed {
            return Err(error.clone());
        }
        let event = match self.step() {
            Ok(None) if self.stream_ended && !matches!(self.incoming, Incoming::Closed) => {
                Err(Error::Ended)
            }
            event => event,
        };
        if let Err(error) = &event {
            self.failed = Some(error.clone());
            if *error == Error::Ended {
                // The peer is gone, and nothing it would read is left to send.
                self.drop_waiting();
                self.closing = Closing::Sent;
            } else if !matches!(self.incoming, Incoming::Handshake(_)) {
                // Before it opens, the peer does not read frames.
                self.close_now(frame::close_code(error).to_be_bytes().into());
            }
        }
        event
    }

    fn step(&mut self) -> Result<Option<WebSocketEvent>, Error> {
        loop {
            match &mut self.incoming {
                Incoming::Handshake(handshake) => {
                    let Some(response) = head::read(&mut self.input)? else {
                        return Ok(None);
                    };
                    let protocol = handshake.check(response)?;
                    self.incoming = Incoming::Header;
                    return Ok(Some(WebSocketEvent::Open { protocol }));
                }
                Incoming::Header => {
                    let Some(header) = frame::read_header(&mut self.input)? else {
                        return Ok(None);
                    };
                    if header.opcode >= frame::CLOSE {
                        self.incoming = Incoming::Control(header);
                        continue;
                    }
                    let begins = header.opcode != frame::CONTINUATION;
                    if begins == self.in_message {
                        return Err(Error::Malformed("a fragment out of order"));
                    }
                    if header.length > (MAX_MESSAGE - self.message.len()) as u64 {
                        return Err(Error::TooLarge("a message"));
                    }
                    self.in_message = !header.fin;
                    if begins {
                        self.message_opcode = header.opcode;
                    }
                    self.incoming = Incoming::Payload(header, header.length);
                }
                Incoming::Control(header) => {
                    let header = *header;
                    if (self.input.peek().len() as u64) < header.length {
                        return Ok(None);
                    }
                    let payload = self.input.take_up_to(header.length).to_vec();
                    self.incoming = Incoming::Header;
                    match header.opcode {
                        frame::PING => {
                            // It takes the place of a pong that has not gone out
                            // yet, so that pings cannot pile up.
                            self.pong = Some(payload);
                            self.fill();
                        }
                        frame::PONG => return Ok(Some(WebSocketEvent::Pong(payload))),
                        _ => {
                            let (code, reason) = frame::read_close(&payload)?;
                            self.incoming = Incoming::Closed;
                            let answer = code.map_or(Vec::new(), |code| code.to_be_bytes().into());
                            self.close_now(answer);
                            return Ok(Some(WebSocketEvent::Closed { code, reason }));
                        }
                    }
                }
                Incoming::Closed => return Ok(None),
                Incoming::Payload(header, 0) if !header.fin => self.incoming = Incoming::Header,
                Incoming::Payload(_, 0) => {
                    let payload = mem::take(&mut self.message);
                    let message = match self.message_opcode {
                        frame::TEXT => Message::Text(frame::text(payload)?),
                        _ => Message::Binary(payload),
                    };
                    self.incoming = Incoming::Header;
                    return Ok(Some(WebSocketEvent::Message(message)));
                }
                Incoming::Payload(_, left) => {
                    let payload = self.input.take_up_to(*left);
                    if payload.is_empty() {
                        return Ok(None);
                    }
                    *left -= payload.len() as u64;
                    self.message.extend_from_slice(&payload);
                }
            }
        }
    }
}
