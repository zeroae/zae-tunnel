//! smux version 1: many streams over one ordered channel of bytes, in the
//! published format (xtaci/smux, "Specification" in its `README.md`), as the
//! smux that AWS's client and agent are built with has it.
//!
//! A stream that either end closes is over at both: what the end that closed it
//! did not read is lost. No stream has a window of its own, so a stream that is
//! not read stops them all once the bytes of all that wait to be read are as many
//! as an end holds. The client opens the streams, as with AWS's.

use std::{
    collections::{BTreeMap, VecDeque},
    mem,
};

use bytes::{Buf, Bytes, BytesMut};

use super::{Event, StreamId};

/// The first frames that a client sends: each is empty, of any stream.
const FIRST: [[u8; 4]; 2] = [[VERSION, SYN, 0, 0], [VERSION, NOP, 0, 0]];

/// Whether what a client says first begins as a connection of this does, once there is
/// enough of it.
pub(super) fn begins(first: &[u8]) -> Option<bool> {
    let count = first.len().min(4);
    if !FIRST.iter().any(|frame| frame[..count] == first[..count]) {
        return Some(false);
    }
    (count == 4).then_some(true)
}

/// How long a header is.
const HEADER: usize = 8;

const VERSION: u8 = 1;
const SYN: u8 = 0;
const FIN: u8 = 1;
const PSH: u8 = 2;
const NOP: u8 = 3;

/// The most of a stream that goes out in one frame, as with AWS's.
const MAX_PAYLOAD: usize = 32 * 1024;

/// The most of a stream that waits to go out.
const UNSENT: usize = 64 * 1024;

/// The bytes at which what waits to be read is too much for more to come, as with
/// AWS's.
const UNREAD: usize = 4 << 20;

/// The most of a stream that is read at once, so that a driver which reads once holds
/// little of it.
const PIECE: usize = 16 * 1024;

/// The most streams that are open at once.
const STREAMS: usize = 256;

/// The most streams whose refusal waits to go out.
const REFUSED: usize = 1024;

#[derive(Default)]
struct Stream {
    /// What came in and was not read yet.
    unread: BytesMut,
    /// Whether what comes in is put out.
    reading: bool,
    /// What waits to go out.
    unsent: VecDeque<u8>,
    /// The frame that opens it has to go out.
    opening: bool,
    /// It is closed at this end, and the frame that says so has to go out.
    closing: bool,
    /// The other end closed it.
    closed: bool,
    /// The event that says it is open has to be taken.
    opened: bool,
    /// A write was cut short, and no event has said that there is room.
    blocked: bool,
    /// It is in the queue of streams with a frame to go out.
    in_turns: bool,
    /// It is in the queue of streams with events.
    in_events: bool,
}

impl Stream {
    fn has_frame(&self) -> bool {
        self.opening || self.closing || !self.unsent.is_empty()
    }
}

/// The payload that is coming in.
struct Payload {
    stream: StreamId,
    left: usize,
}

/// One end of a connection.
pub(super) struct Smux {
    /// Whether it is the end that opens the streams.
    client: bool,
    /// The id of the next stream, if one is left.
    next_id: Option<u32>,
    streams: BTreeMap<StreamId, Stream>,
    /// The bytes that wait to be read.
    unread: usize,
    /// The streams with a frame to go out, in turn.
    turns: VecDeque<StreamId>,
    /// The streams with events.
    events: VecDeque<StreamId>,
    /// The streams that the other end opened and may not.
    refused: VecDeque<StreamId>,
    /// The frame that is going out.
    out: VecDeque<u8>,
    /// The header that is coming in, and how much of it came.
    header: [u8; HEADER],
    header_len: usize,
    payload: Option<Payload>,
    /// A frame that keeps the connection alive has to go out.
    nop: bool,
    /// A frame came in since it was asked.
    heard: bool,
}

impl Smux {
    pub(super) fn new(client: bool) -> Smux {
        Smux {
            client,
            // AWS's passes over the first.
            next_id: Some(3),
            streams: BTreeMap::new(),
            unread: 0,
            turns: VecDeque::new(),
            events: VecDeque::new(),
            refused: VecDeque::new(),
            out: VecDeque::new(),
            header: [0; HEADER],
            header_len: 0,
            payload: None,
            nop: false,
            heard: false,
        }
    }

    /// Opens a stream, unless as many are open as may be.
    pub(super) fn open(&mut self) -> Option<StreamId> {
        if !self.client || self.streams.len() >= STREAMS {
            return None;
        }
        let id = self.next_id?;
        self.next_id = id.checked_add(2);
        let id = StreamId(id);
        let stream = Stream {
            reading: true,
            opening: true,
            ..Stream::default()
        };
        self.streams.insert(id, stream);
        self.has_frame(id);
        Some(id)
    }

    /// Takes what fits of the bytes and says how much that was.
    pub(super) fn write(&mut self, id: StreamId, bytes: &[u8]) -> usize {
        let Some(stream) = self.live(id) else {
            return 0;
        };
        if stream.closed {
            // The other end would discard it.
            return bytes.len();
        }
        let count = bytes.len().min(UNSENT - stream.unsent.len());
        stream.unsent.extend(&bytes[..count]);
        stream.blocked |= count < bytes.len();
        self.has_frame(id);
        count
    }

    /// Whether to put out what comes in on a stream.
    pub(super) fn reading(&mut self, id: StreamId, reading: bool) {
        if let Some(stream) = self.live(id) {
            stream.reading = reading;
            self.has_event(id);
        }
    }

    /// Closes a stream, once what it took has gone out.
    pub(super) fn close(&mut self, id: StreamId) {
        let Some(stream) = self.live(id) else {
            return;
        };
        stream.closing = true;
        stream.opened = false;
        let unread = mem::take(&mut stream.unread);
        self.unread -= unread.len();
        self.has_frame(id);
    }

    /// Puts out all that came in, whether or not it was to be read.
    pub(super) fn read_all(&mut self) {
        let ids: Vec<StreamId> = self.streams.keys().copied().collect();
        for id in ids {
            self.reading(id, true);
        }
    }

    /// Sends a frame that keeps the connection alive.
    pub(super) fn keep_alive(&mut self) {
        self.nop = true;
    }

    /// Whether a frame came in since this was last asked.
    pub(super) fn heard(&mut self) -> bool {
        mem::take(&mut self.heard)
    }

    /// Whether there is no room for more to come in.
    pub(super) fn is_full(&self) -> bool {
        self.unread >= UNREAD
    }

    /// The next thing that happened.
    pub(super) fn next_event(&mut self) -> Option<Event> {
        while let Some(&id) = self.events.front() {
            if let Some(stream) = self.live(id) {
                if mem::take(&mut stream.opened) {
                    return Some(Event::Opened(id));
                }
                if stream.reading && !stream.unread.is_empty() {
                    let count = stream.unread.len().min(PIECE);
                    // A copy keeps nothing of what is not read.
                    let bytes = Bytes::copy_from_slice(&stream.unread[..count]);
                    stream.unread.advance(count);
                    if stream.unread.is_empty() {
                        stream.unread = BytesMut::new();
                    }
                    self.unread -= count;
                    return Some(Event::Bytes { stream: id, bytes });
                }
                if stream.blocked && stream.unsent.len() <= UNSENT / 2 {
                    stream.blocked = false;
                    return Some(Event::Writable(id));
                }
                stream.in_events = false;
                if stream.closed && stream.unread.is_empty() {
                    // The other end discards all but this end's own close.
                    self.close(id);
                    self.events.pop_front();
                    return Some(Event::Closed(id));
                }
            }
            self.events.pop_front();
        }
        None
    }

    /// Takes bytes that came out of the channel, in pieces of any size. Says what
    /// is wrong with them, where the channel cannot go on.
    pub(super) fn receive(&mut self, mut bytes: &[u8]) -> Result<(), &'static str> {
        while !bytes.is_empty() {
            let taken = match self.payload.take() {
                None => self.receive_header(bytes)?,
                Some(payload) => self.receive_payload(payload, bytes),
            };
            bytes = &bytes[taken..];
        }
        Ok(())
    }

    fn receive_header(&mut self, bytes: &[u8]) -> Result<usize, &'static str> {
        let room = &mut self.header[self.header_len..];
        let count = bytes.len().min(room.len());
        room[..count].copy_from_slice(&bytes[..count]);
        self.header_len += count;
        if self.header_len == HEADER {
            self.header_len = 0;
            self.heard = true;
            self.receive_frame()?;
        }
        Ok(count)
    }

    fn receive_frame(&mut self) -> Result<(), &'static str> {
        let [version, command, l0, l1, id @ ..] = self.header;
        let id = StreamId(u32::from_le_bytes(id));
        if version != VERSION {
            return Err("a frame of another version");
        }
        match command {
            SYN => return self.receive_open(id),
            FIN => {
                if let Some(stream) = self.streams.get_mut(&id) {
                    stream.closed = true;
                    stream.unsent.clear();
                    stream.blocked = false;
                    self.has_event(id);
                }
            }
            PSH => {
                let left = u16::from_le_bytes([l0, l1]).into();
                self.payload = (left > 0).then_some(Payload { stream: id, left });
            }
            NOP => {}
            _ => return Err("a frame of an unknown command"),
        }
        Ok(())
    }

    fn receive_open(&mut self, id: StreamId) -> Result<(), &'static str> {
        if (id.0 % 2 == 1) == self.client {
            return Err("a stream with an id of the other end's");
        }
        if self.streams.contains_key(&id) {
            return Ok(());
        }
        if self.client || self.streams.len() >= STREAMS {
            if self.refused.len() == REFUSED {
                return Err("more streams than it takes refusals of");
            }
            self.refused.push_back(id);
            return Ok(());
        }
        let stream = Stream {
            reading: true,
            opened: true,
            ..Stream::default()
        };
        self.streams.insert(id, stream);
        self.has_event(id);
        Ok(())
    }

    fn receive_payload(&mut self, mut payload: Payload, bytes: &[u8]) -> usize {
        let count = bytes.len().min(payload.left);
        // A stream that is not there may be one that this end closed, for which
        // the other end sent this before it knew.
        if let Some(stream) = self.live(payload.stream)
            && !stream.closed
        {
            stream.unread.extend_from_slice(&bytes[..count]);
            self.unread += count;
            self.has_event(payload.stream);
        }
        payload.left -= count;
        self.payload = Some(payload).filter(|payload| payload.left > 0);
        count
    }

    /// The next bytes to put into the channel, as many as it takes. No frame that begins
    /// carries more than `payload`.
    pub(super) fn transmit(&mut self, most: usize, payload: usize) -> Vec<u8> {
        let mut bytes = Vec::new();
        while bytes.len() < most && (!self.out.is_empty() || self.next_frame(payload)) {
            let count = self.out.len().min(most - bytes.len());
            bytes.extend(self.out.drain(..count));
        }
        bytes
    }

    /// Puts the next frame into `out`, if there is one.
    fn next_frame(&mut self, payload: usize) -> bool {
        if mem::take(&mut self.nop) {
            self.put(NOP, StreamId(0), 0);
            return true;
        }
        if let Some(id) = self.refused.pop_front() {
            self.put(FIN, id, 0);
            return true;
        }
        let Some(id) = self.turns.pop_front() else {
            return false;
        };
        // A stream is there for as long as it has a turn.
        let stream = self.streams.entry(id).or_default();
        stream.in_turns = false;
        if mem::take(&mut stream.opening) {
            self.put(SYN, id, 0);
        } else if !stream.unsent.is_empty() {
            let length = stream.unsent.len().min(MAX_PAYLOAD).min(payload);
            let payload: Vec<u8> = stream.unsent.drain(..length).collect();
            self.put(PSH, id, length as u16);
            self.out.extend(payload);
            self.has_event(id);
        } else {
            self.put(FIN, id, 0);
            self.streams.remove(&id);
        }
        self.has_frame(id);
        true
    }

    fn put(&mut self, command: u8, id: StreamId, length: u16) {
        self.out.extend([VERSION, command]);
        self.out.extend(length.to_le_bytes());
        self.out.extend(id.0.to_le_bytes());
    }

    /// A stream that this end has not closed.
    fn live(&mut self, id: StreamId) -> Option<&mut Stream> {
        self.streams.get_mut(&id).filter(|stream| !stream.closing)
    }

    fn has_frame(&mut self, id: StreamId) {
        if let Some(stream) = self.streams.get_mut(&id)
            && stream.has_frame()
            && !mem::replace(&mut stream.in_turns, true)
        {
            self.turns.push_back(id);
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
