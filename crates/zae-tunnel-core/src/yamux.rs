//! yamux: many streams over one ordered channel of bytes, each with a window of
//! its own, in the published format (hashicorp/yamux, `spec.md`). The comments
//! here name the sections of that specification.
//!
//! The channel is whatever its caller makes it (ADR-0001-004): the caller gives
//! [`Multiplexer::receive`] what came out of the channel, and puts what
//! [`Multiplexer::transmit`] gives into it.
//!
//! ```
//! use zae_tunnel_core::yamux::{Event, Limits, Multiplexer, Read};
//!
//! let mut client = Multiplexer::client(Limits::default());
//! let mut server = Multiplexer::server(Limits::default());
//!
//! let stream = client.open().unwrap();
//! assert_eq!(client.write(stream, b"hello"), Ok(5));
//! client.finish(stream).unwrap();
//!
//! let mut channel = [0; 1024];
//! let count = client.transmit(&mut channel);
//! server.receive(&channel[..count]);
//!
//! assert_eq!(server.next_event(), Ok(Some(Event::Opened(stream))));
//! assert_eq!(server.next_event(), Ok(Some(Event::Readable(stream))));
//! let mut buffer = [0; 1024];
//! assert_eq!(server.read(stream, &mut buffer), Ok(Read::Bytes(5)));
//! assert_eq!(&buffer[..5], b"hello");
//! assert_eq!(server.read(stream, &mut buffer), Ok(Read::Ended));
//! ```
//!
//! Every buffer is bounded. `write` takes what fits, and a stream that is not
//! read is one whose peer may send a window and no more. A stream's window starts
//! at yamux's 256 KiB, and doubles each time half of it was read, out of what the
//! connection's budget has left, so what the streams of a connection hold unread
//! stays within that budget, however many there are. A peer that sends more, or anything else
//! yamux does not allow, ends the connection.

mod error;
mod frame;
mod ids;
mod stream;

use std::{
    collections::{BTreeMap, VecDeque},
    io, mem,
};

pub use error::{Error, GoAway};
use frame::Header;
use ids::Ids;
use stream::{FIRST_WINDOW, Phase, Stream};

/// The most of a stream that goes out in one frame, and so the most that goes out
/// ahead of another stream's.
const MAX_PAYLOAD: usize = 16 * 1024 - frame::HEADER;

/// The most of a stream that waits to go out.
const UNSENT: usize = 64 * 1024;

/// The most frames that wait to go out only because the peer asked for them.
const ANSWERS: usize = 1024;

/// What one end allows its peer.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// How much of a stream the peer may send ahead of what is read of it, which
    /// is also the most this end holds of a stream that is not read. yamux starts
    /// every stream with 256 KiB, so less than that counts as that, and a stream's
    /// window grows past that only as the budget lets it.
    pub window: u32,
    /// How many streams the connection may have open at once, of both ends
    /// together, as libp2p's yamux counts them. One more of the peer's is refused.
    pub streams: usize,
    /// The most this end holds unread of all its streams at once, as libp2p's yamux
    /// keeps a budget for a connection (its `max_connection_receive_window`). The
    /// first window of each of `streams` streams is in it, so less than that counts
    /// as that, and what is left over is what windows grow into.
    pub budget: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        let streams = 256;
        Limits {
            window: FIRST_WINDOW,
            streams,
            budget: streams * FIRST_WINDOW as usize,
        }
    }
}

/// A stream's name, the same at both ends.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct StreamId(pub(crate) u32);

/// What happened.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    /// The peer opened a stream.
    Opened(StreamId),
    /// More of a stream can be read, or its end. It comes again only when more
    /// came in, so a caller reads until [`Read::Waiting`] or [`Read::Ended`].
    Readable(StreamId),
    /// A stream that did not take all of a write can take more.
    Writable(StreamId),
    /// The peer reset a stream, which is over.
    Reset(StreamId),
    /// The peer answered the ping of this value.
    Pong(u32),
}

/// What a read gave.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Read {
    /// This many bytes.
    Bytes(usize),
    /// Nothing, until more comes in.
    Waiting,
    /// Nothing, and no more will come: the peer finished the stream.
    Ended,
}

/// The payload of the data frame that is coming in.
#[derive(Clone, Copy)]
struct Payload {
    /// The stream it is for, if that was there at the header.
    stream: Option<StreamId>,
    left: u32,
    /// The peer sends no more after it.
    fin: bool,
}

/// One end of a connection.
pub struct Multiplexer {
    /// The window that a stream that is read grows to, at this end.
    window: u32,
    max_streams: usize,
    budget: usize,
    /// How much the windows of the streams that are there grew past their first.
    grown: usize,
    /// What is left of this end's ids over two.
    parity: u32,
    /// The id of the next stream that this end opens, if one is left.
    next_id: Option<u32>,
    peer_ids: Ids,
    streams: BTreeMap<StreamId, Stream>,
    /// The streams with a frame to go out ahead of any bytes.
    control: VecDeque<StreamId>,
    /// The streams with bytes or an end to go out, in turn.
    data: VecDeque<StreamId>,
    /// The streams with events.
    events: VecDeque<StreamId>,
    /// The frame that is going out, and how much of it went.
    out: Vec<u8>,
    out_sent: usize,
    /// The header that is coming in, and how much of it came.
    header: [u8; frame::HEADER],
    header_len: usize,
    payload: Option<Payload>,
    /// Answers to pings, and refusals of streams.
    answers: VecDeque<Header>,
    /// A ping that has not gone out.
    ping: Option<u32>,
    /// A ping that has no answer yet.
    pinged: Option<u32>,
    pong: Option<u32>,
    /// The go-away that has not gone out.
    go_away: Option<GoAway>,
    /// Why the connection is over.
    ended: Option<Error>,
}

impl Multiplexer {
    /// The end whose streams have the odd ids ("StreamID Field").
    pub fn client(limits: Limits) -> Multiplexer {
        Multiplexer::new(1, limits)
    }

    /// The end whose streams have the even ids.
    pub fn server(limits: Limits) -> Multiplexer {
        Multiplexer::new(2, limits)
    }

    fn new(first_id: u32, limits: Limits) -> Multiplexer {
        Multiplexer {
            window: limits.window.max(FIRST_WINDOW),
            max_streams: limits.streams,
            budget: limits.budget.max(limits.streams * FIRST_WINDOW as usize),
            grown: 0,
            parity: first_id % 2,
            next_id: Some(first_id),
            peer_ids: Ids::default(),
            streams: BTreeMap::new(),
            control: VecDeque::new(),
            data: VecDeque::new(),
            events: VecDeque::new(),
            out: Vec::new(),
            out_sent: 0,
            header: [0; frame::HEADER],
            header_len: 0,
            payload: None,
            answers: VecDeque::new(),
            ping: None,
            pinged: None,
            pong: None,
            go_away: None,
            ended: None,
        }
    }

    /// Opens a stream, which can be written to at once ("Opening a stream").
    pub fn open(&mut self) -> Result<StreamId, Error> {
        self.check()?;
        let id = self.next_id.ok_or(Error::TooManyStreams)?;
        if self.streams.len() >= self.max_streams {
            return Err(Error::TooManyStreams);
        }
        self.next_id = id.checked_add(2);
        let id = StreamId(id);
        self.streams.insert(id, Stream::new(frame::SYN));
        self.wants_control(id);
        Ok(id)
    }

    /// Takes what fits of the bytes and says how much that was. If it was not all
    /// of them, [`Event::Writable`] says when the stream can take more.
    pub fn write(&mut self, stream: StreamId, bytes: &[u8]) -> Result<usize, Error> {
        self.check()?;
        let id = stream;
        let stream = self.live(id)?;
        if stream.finished {
            return Err(Error::Finished);
        }
        let count = bytes.len().min(UNSENT - stream.unsent.len());
        stream.unsent.extend(&bytes[..count]);
        stream.blocked |= count < bytes.len();
        self.wants_data(id);
        Ok(count)
    }

    /// Reads what came in, into a buffer that is not empty. It makes room for the
    /// peer to send more. A stream is over, and leaves its place to another, once
    /// this end has finished it and read it to its end, or either end reset it.
    pub fn read(&mut self, stream: StreamId, buffer: &mut [u8]) -> Result<Read, Error> {
        let id = stream;
        let stream = self.live(id)?;
        if stream.held {
            return Ok(Read::Waiting);
        }
        if !stream.unread.is_empty() {
            // Reading what is in memory does not fail.
            let count = io::Read::read(&mut stream.unread, buffer).unwrap_or(0);
            if stream.window_read() >= stream.window / 2 {
                self.wants_control(id);
            }
            return Ok(Read::Bytes(count));
        }
        if !stream.peer_finished {
            self.check()?;
            return Ok(Read::Waiting);
        }
        stream.end_read = true;
        self.forget_if_over(id);
        Ok(Read::Ended)
    }

    /// Ends what this end sends on a stream, once what it took has gone out
    /// ("Closing a stream"). What the peer sends can still be read.
    pub fn finish(&mut self, stream: StreamId) -> Result<(), Error> {
        self.check()?;
        self.live(stream)?.finished = true;
        self.wants_data(stream);
        Ok(())
    }

    /// Ends a stream at once at both ends, with what it holds. Says whether it was
    /// not over already.
    pub fn reset(&mut self, stream: StreamId) -> bool {
        let id = stream;
        let Ok(stream) = self.live(id) else {
            return false;
        };
        if stream.opening == frame::SYN || (stream.fin_sent && stream.peer_finished) {
            // The peer does not know it, or has no more to do with it.
            self.forget(id);
            return true;
        }
        stream.reset(Phase::ResetHere);
        stream.opened = false;
        self.wants_control(id);
        true
    }

    /// Gives up what a stream holds, and sends no more of it, nor its end. Says whether
    /// it is there still: it is over if both ends had finished it.
    pub(crate) fn mute(&mut self, stream: StreamId) -> bool {
        let id = stream;
        let Ok(stream) = self.live(id) else {
            return false;
        };
        if stream.fin_sent && stream.peer_finished {
            self.forget(id);
            return false;
        }
        stream.mute();
        true
    }

    /// Moves nothing more of a stream, either way, until it is [let go](Multiplexer::let_go):
    /// none of its bytes, nor its end, goes out, and what came in is not read. What its
    /// caller writes waits, and its reset still goes out.
    pub(crate) fn hold(&mut self, stream: StreamId) {
        if let Ok(stream) = self.live(stream) {
            stream.held = true;
        }
    }

    /// Moves a stream that was held again, from where it was.
    pub(crate) fn let_go(&mut self, stream: StreamId) {
        let id = stream;
        let Ok(stream) = self.live(id) else {
            return;
        };
        if !mem::replace(&mut stream.held, false) {
            return;
        }
        stream.readable |= !stream.unread.is_empty() || stream.peer_finished;
        self.has_event(id);
        self.wants_data(id);
    }

    /// Asks the peer for a pong of this value. It takes the place of a ping that
    /// has no answer yet.
    pub fn ping(&mut self, value: u32) {
        self.ping = Some(value);
        self.pinged = None;
    }

    /// Ends the connection ("Session termination"). What waits to go out on its
    /// streams does not: a caller that wants it to finishes them first.
    pub fn go_away(&mut self) {
        if self.ended.is_none() {
            self.end(Error::Closed, Some(GoAway::Normal));
        }
    }

    /// The next thing that happened. Once the connection is over and all that
    /// happened before was taken, it says why the connection is over.
    pub fn next_event(&mut self) -> Result<Option<Event>, Error> {
        while let Some(&id) = self.events.front() {
            if let Some(stream) = self.streams.get_mut(&id) {
                if mem::take(&mut stream.opened) {
                    return Ok(Some(Event::Opened(id)));
                }
                if mem::take(&mut stream.readable) {
                    return Ok(Some(Event::Readable(id)));
                }
                if mem::take(&mut stream.writable) {
                    return Ok(Some(Event::Writable(id)));
                }
                stream.in_events = false;
                if stream.phase == Phase::ResetByPeer {
                    self.forget(id);
                    return Ok(Some(Event::Reset(id)));
                }
            }
            self.events.pop_front();
        }
        if let Some(value) = self.pong.take() {
            return Ok(Some(Event::Pong(value)));
        }
        self.check().map(|()| None)
    }

    /// Takes bytes that came out of the channel, in pieces of any size.
    pub fn receive(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() && self.ended.is_none() {
            let taken = match self.payload {
                None => self.receive_header(bytes),
                Some(payload) => self.receive_payload(payload, bytes),
            };
            bytes = &bytes[taken..];
        }
    }

    fn receive_header(&mut self, bytes: &[u8]) -> usize {
        let room = &mut self.header[self.header_len..];
        let count = bytes.len().min(room.len());
        room[..count].copy_from_slice(&bytes[..count]);
        self.header_len += count;
        if self.header_len == frame::HEADER {
            self.header_len = 0;
            if let Err(what) = self.receive_frame(Header::read(self.header)) {
                self.end(Error::Violation(what), Some(GoAway::ProtocolError));
            }
        }
        count
    }

    fn receive_frame(&mut self, header: Header) -> Result<(), &'static str> {
        if header.version != 0 {
            return Err("a frame of an unknown version");
        }
        match header.kind {
            frame::DATA | frame::WINDOW_UPDATE => self.receive_stream_frame(header),
            frame::PING => self.receive_ping(header),
            frame::GO_AWAY if header.stream != 0 => Err("a go-away of a stream"),
            frame::GO_AWAY => {
                self.end(Error::GoAway(GoAway::read(header.length)), None);
                Ok(())
            }
            _ => Err("a frame of an unknown type"),
        }
    }

    fn receive_ping(&mut self, header: Header) -> Result<(), &'static str> {
        if header.stream != 0 {
            return Err("a ping of a stream");
        }
        if header.has(frame::ACK) {
            if self.pinged == Some(header.length) {
                self.pinged = None;
                self.pong = Some(header.length);
            }
            return Ok(());
        }
        if !header.has(frame::SYN) {
            return Err("a ping that neither asks nor answers");
        }
        self.answer(Header::new(frame::PING, frame::ACK, 0, header.length))
    }

    fn answer(&mut self, answer: Header) -> Result<(), &'static str> {
        if self.answers.len() == ANSWERS {
            return Err("more to answer than it takes answers");
        }
        self.answers.push_back(answer);
        Ok(())
    }

    fn receive_stream_frame(&mut self, header: Header) -> Result<(), &'static str> {
        let id = StreamId(header.stream);
        if id.0 == 0 {
            return Err("a stream with the session's id");
        }
        let is_data = header.kind == frame::DATA;
        if header.has(frame::RST) {
            if let Ok(stream) = self.live(id) {
                stream.reset(Phase::ResetByPeer);
                self.has_event(id);
            }
        } else if header.has(frame::SYN) {
            self.receive_open(id)?;
        }
        // A stream that is not there may be one that this end is done with, for
        // which the peer sent this before it knew.
        let is_live = if let Ok(stream) = self.live(id) {
            if !is_data {
                let window = stream.send_window.checked_add(header.length);
                stream.send_window = window.ok_or("a window that is too large")?;
                self.wants_data(id);
            } else if header.length > 0 && stream.peer_finished {
                return Err("bytes after a stream's end");
            } else if header.length > stream.receive_window {
                return Err("bytes over a stream's window");
            }
            true
        } else {
            false
        };
        let fin = header.has(frame::FIN);
        if is_data && header.length > 0 {
            self.payload = Some(Payload {
                stream: is_live.then_some(id),
                left: header.length,
                fin,
            });
        } else if fin {
            self.receive_fin(id);
        }
        Ok(())
    }

    fn receive_open(&mut self, id: StreamId) -> Result<(), &'static str> {
        if id.0 % 2 == self.parity {
            return Err("a stream with an id of the other end's");
        }
        if !self.peer_ids.take(id.0) {
            return Err("a stream with an id that was used");
        }
        if self.streams.len() >= self.max_streams {
            return self.answer(Header::new(frame::WINDOW_UPDATE, frame::RST, id.0, 0));
        }
        let mut stream = Stream::new(frame::ACK);
        stream.opened = true;
        self.streams.insert(id, stream);
        self.wants_control(id);
        self.has_event(id);
        Ok(())
    }

    fn receive_payload(&mut self, mut payload: Payload, bytes: &[u8]) -> usize {
        let count = bytes.len().min(payload.left as usize);
        payload.left -= count as u32;
        if let Some(id) = payload.stream
            && let Ok(stream) = self.live(id)
        {
            stream.unread.extend(&bytes[..count]);
            stream.receive_window -= count as u32;
            stream.readable = true;
            self.has_event(id);
        }
        self.payload = Some(payload).filter(|payload| payload.left > 0);
        if let (Some(id), 0, true) = (payload.stream, payload.left, payload.fin) {
            self.receive_fin(id);
        }
        count
    }

    fn receive_fin(&mut self, id: StreamId) {
        if let Ok(stream) = self.live(id)
            && !mem::replace(&mut stream.peer_finished, true)
        {
            stream.readable = true;
            self.has_event(id);
        }
    }

    /// Fills the buffer with what there is to put into the channel, and says how
    /// much that was. What waits on a stream is cut into frames here, so a caller
    /// that asks for no more than the channel takes lets a small write out soon.
    pub fn transmit(&mut self, buffer: &mut [u8]) -> usize {
        self.fill(buffer, |mux, _| mux.next_frame(MAX_PAYLOAD))
    }

    /// As [`Multiplexer::transmit`], with no frame that goes out in part, so that a frame
    /// that is to go [ahead](Multiplexer::transmit_ahead) of others waits for none.
    pub(crate) fn transmit_whole(&mut self, buffer: &mut [u8]) -> usize {
        self.fill(buffer, |mux, room| match room.checked_sub(frame::HEADER) {
            None | Some(0) => false,
            Some(payload) => mux.next_frame(payload.min(MAX_PAYLOAD)),
        })
    }

    /// Likewise, with nothing of any stream but this one's bytes, and the frames that
    /// carry no bytes.
    pub(crate) fn transmit_ahead(&mut self, stream: Option<StreamId>, buffer: &mut [u8]) -> usize {
        let has_data = stream.is_some_and(|stream| self.data.contains(&stream));
        let has_control = self.ping.is_some() || self.go_away.is_some();
        if !has_data && !has_control && self.answers.is_empty() && self.control.is_empty() {
            return 0;
        }
        self.fill(buffer, |mux, room| {
            let Some(payload) = room.checked_sub(frame::HEADER) else {
                return false;
            };
            if mux.ended.is_some() {
                return mux.next_frame(0);
            }
            if mux.next_answer() || mux.next_control() {
                return true;
            }
            let Some(at) = mux.data.iter().position(|queued| Some(*queued) == stream) else {
                return false;
            };
            payload > 0
                && mux
                    .data
                    .remove(at)
                    .is_some_and(|id| mux.data_frame(id, payload.min(MAX_PAYLOAD)))
        })
    }

    /// Fills the buffer with what goes out, where `next` puts the next frame into `out`
    /// for so much room, if there is one.
    fn fill(&mut self, buffer: &mut [u8], next: impl Fn(&mut Self, usize) -> bool) -> usize {
        let mut written = 0;
        while written < buffer.len() {
            if self.out_sent == self.out.len() {
                self.out.clear();
                self.out_sent = 0;
                if !next(self, buffer.len() - written) {
                    break;
                }
            }
            let waits = &self.out[self.out_sent..];
            let count = waits.len().min(buffer.len() - written);
            buffer[written..][..count].copy_from_slice(&waits[..count]);
            self.out_sent += count;
            written += count;
        }
        written
    }

    /// Puts the next frame into `out`, if there is one, with a payload of at most so much.
    fn next_frame(&mut self, most: usize) -> bool {
        if self.ended.is_some() {
            let go_away = self.go_away.take();
            return go_away
                .is_some_and(|code| self.put(Header::new(frame::GO_AWAY, 0, 0, code.code())));
        }
        self.next_answer() || self.next_control() || self.next_data(most)
    }

    fn put(&mut self, header: Header) -> bool {
        self.out.extend_from_slice(&header.bytes());
        true
    }

    fn next_answer(&mut self) -> bool {
        if let Some(value) = self.ping.take() {
            self.pinged = Some(value);
            return self.put(Header::new(frame::PING, frame::SYN, 0, value));
        }
        let answer = self.answers.pop_front();
        answer.is_some_and(|header| self.put(header))
    }

    fn next_control(&mut self) -> bool {
        while let Some(id) = self.control.pop_front() {
            let (grows_to, room) = (self.window, self.room_to_grow());
            let Some(stream) = self.streams.get_mut(&id) else {
                continue;
            };
            stream.in_control = false;
            let (flags, update) = match stream.phase {
                Phase::Live => {
                    let flags = mem::take(&mut stream.opening);
                    if stream.window_read() >= stream.window / 2 {
                        // Half of it was read: it doubles, as far as the budget lets it.
                        let room = u32::try_from(room).unwrap_or(u32::MAX);
                        let grows = stream.window.min(grows_to - stream.window).min(room);
                        stream.window += grows;
                        self.grown += grows as usize;
                    }
                    (flags, stream.window_read())
                }
                Phase::ResetHere => (frame::RST, 0),
                Phase::ResetByPeer => continue,
            };
            if flags == 0 && update == 0 {
                continue;
            }
            stream.receive_window += update;
            if flags == frame::RST {
                self.forget(id);
            }
            return self.put(Header::new(frame::WINDOW_UPDATE, flags, id.0, update));
        }
        false
    }

    fn next_data(&mut self, most: usize) -> bool {
        while let Some(id) = self.data.pop_front() {
            if self.data_frame(id, most) {
                return true;
            }
        }
        false
    }

    /// Puts the next frame of a stream that left its queue into `out`, if it has one.
    fn data_frame(&mut self, id: StreamId, most: usize) -> bool {
        let Some(stream) = self.streams.get_mut(&id) else {
            return false;
        };
        stream.in_data = false;
        if stream.phase != Phase::Live || stream.held {
            return false;
        }
        let window = stream.send_window as usize;
        let length = stream.unsent.len().min(most).min(window);
        stream.fin_sent = stream.finished && length == stream.unsent.len();
        let flags = if stream.fin_sent { frame::FIN } else { 0 };
        let header = Header::new(frame::DATA, flags, id.0, length as u32);
        self.out.extend_from_slice(&header.bytes());
        let (first, second) = stream.unsent.as_slices();
        let first = &first[..length.min(first.len())];
        self.out.extend_from_slice(first);
        self.out.extend_from_slice(&second[..length - first.len()]);
        stream.unsent.drain(..length);
        stream.send_window -= length as u32;
        if stream.blocked && stream.unsent.len() <= UNSENT / 2 {
            stream.blocked = false;
            stream.writable = true;
            self.has_event(id);
        }
        self.wants_data(id);
        self.forget_if_over(id);
        true
    }

    /// Ends the connection, of which nothing more comes in, and nothing goes out
    /// but the rest of a frame and the go-away.
    fn end(&mut self, error: Error, go_away: Option<GoAway>) {
        self.ended = Some(error);
        self.go_away = go_away;
    }

    /// The streams that are not over.
    pub(crate) fn streams(&self) -> impl Iterator<Item = StreamId> {
        let live = |(_, stream): &(&StreamId, &Stream)| stream.phase == Phase::Live;
        self.streams.iter().filter(live).map(|(id, _)| *id)
    }

    /// Whether every write and every end of a stream went out, and every frame that
    /// opens one or makes room.
    pub(crate) fn is_sent(&self) -> bool {
        let out = self.out_sent == self.out.len() && self.control.is_empty();
        out && self.streams.values().all(Stream::is_sent)
    }

    pub(crate) fn check(&self) -> Result<(), Error> {
        self.ended.map_or(Ok(()), Err)
    }

    /// What the budget has left for windows to grow into: the first windows of as
    /// many streams as may be open stay in it, as libp2p's yamux keeps them.
    fn room_to_grow(&self) -> usize {
        let first_windows = self.max_streams * FIRST_WINDOW as usize;
        self.budget - first_windows - self.grown
    }

    /// A stream that neither end has reset.
    fn live(&mut self, id: StreamId) -> Result<&mut Stream, Error> {
        match self.streams.get_mut(&id) {
            Some(stream) if stream.phase == Phase::Live => Ok(stream),
            _ => Err(Error::NoStream),
        }
    }

    fn forget_if_over(&mut self, id: StreamId) {
        if self.streams.get(&id).is_some_and(Stream::is_over) {
            self.forget(id);
        }
    }

    fn forget(&mut self, id: StreamId) {
        if let Some(stream) = self.streams.remove(&id) {
            self.grown -= (stream.window - FIRST_WINDOW) as usize;
        }
        for queue in [&mut self.control, &mut self.data, &mut self.events] {
            queue.retain(|queued| *queued != id);
        }
    }

    fn wants_control(&mut self, id: StreamId) {
        if let Some(stream) = self.streams.get_mut(&id)
            && !mem::replace(&mut stream.in_control, true)
        {
            self.control.push_back(id);
        }
    }

    fn wants_data(&mut self, id: StreamId) {
        if let Some(stream) = self.streams.get_mut(&id)
            && stream.has_data()
            && !mem::replace(&mut stream.in_data, true)
        {
            self.data.push_back(id);
        }
    }

    fn has_event(&mut self, id: StreamId) {
        if let Some(stream) = self.streams.get_mut(&id)
            && !mem::replace(&mut stream.in_events, true)
        {
            self.events.push_back(id);
        }
    }
}
