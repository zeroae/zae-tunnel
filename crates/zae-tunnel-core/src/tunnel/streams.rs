//! The streams of a channel. A stream that a client opens begins with the name of
//! its mapping, after the name's length as one byte.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    CallError, Error, Event,
    reserved::{self, Message, Reserved},
};
use crate::{
    grant::Refusal,
    yamux::{self, GoAway, Limits, Multiplexer, Read, StreamId},
};

/// How much of a stream that is read may be on its way, or unread, at once, as far
/// as `BUDGET` lets it. A stream carries at most this much a round trip, so yamux's
/// own 256 KiB held one to 13 MB/s over the 20 ms round trip to AWS's session
/// service. With 2 MiB the session layer's window limits it instead
/// (`docs/research/2026-12-05-where-a-transfer-spends-its-time.md`, "Answer").
const WINDOW: u32 = 2 << 20;

/// The most an end holds unread of all of a session's streams. Each of the 256 streams
/// a session may have has yamux's 256 KiB of it, 64 MiB in all, and the 8 MiB left
/// lets four streams at once grow to the whole of `WINDOW`.
const BUDGET: usize = 72 << 20;

/// What one end allows the other.
fn limits() -> Limits {
    Limits {
        window: WINDOW,
        budget: BUDGET,
        ..Limits::default()
    }
}

/// What happened to a stream.
pub(super) enum Happened {
    /// What its driver is to know, or nothing.
    Event(Option<Event>),
    /// The client opened a stream to the mapping of this name.
    Named(StreamId, Vec<u8>),
    /// A message came in on the reserved stream.
    Message(Message),
}

pub(super) struct Streams {
    mux: Multiplexer,
    /// Only the client opens streams.
    is_client: bool,
    reserved: Reserved,
    /// The mapping of each stream that the client opened, or the agent let through, and of
    /// some that are over.
    mappings: BTreeMap<StreamId, String>,
    /// The streams that the agent's driver is not told of.
    untold: BTreeMap<StreamId, Untold>,
    /// The other end said that it takes no further grants.
    no_grants: bool,
    /// Nothing more that happened is to be known.
    over: bool,
}

enum Untold {
    /// What came in of its mapping's name, and of the length before it.
    Naming(Vec<u8>),
    /// It is the client's to reset, after it read why.
    Refused,
}

impl Streams {
    /// The client's, which opens the reserved stream.
    pub(super) fn client() -> Streams {
        let mut streams = Streams::new(Multiplexer::client(limits()), true);
        let stream = streams.mux.open();
        let stream = stream.expect("no limit is below one stream");
        streams.reserved.opened(stream);
        let supports = [reserved::GRANT_ANSWER, reserved::REFUSED];
        streams.reserved.send(reserved::SUPPORTS, &supports);
        streams
    }

    pub(super) fn agent() -> Streams {
        let mut streams = Streams::new(Multiplexer::server(limits()), false);
        let supports = [reserved::GRANT];
        streams.reserved.send(reserved::SUPPORTS, &supports);
        streams
    }

    fn new(mux: Multiplexer, is_client: bool) -> Streams {
        Streams {
            mux,
            is_client,
            reserved: Reserved::default(),
            mappings: BTreeMap::new(),
            untold: BTreeMap::new(),
            no_grants: false,
            over: false,
        }
    }

    pub(super) fn open(&mut self, mapping: &str) -> Result<StreamId, CallError> {
        let length = u8::try_from(mapping.len()).map_err(|_| CallError::MappingName)?;
        let stream = self.mux.open()?;
        // A stream that was just opened has room for it.
        self.mux
            .write(stream, &[&[length], mapping.as_bytes()].concat())?;
        self.leads(stream, mapping);
        Ok(stream)
    }

    pub(super) fn write(&mut self, stream: StreamId, bytes: &[u8]) -> Result<usize, CallError> {
        self.known(stream)?;
        Ok(self.mux.write(stream, bytes)?)
    }

    pub(super) fn read(&mut self, stream: StreamId, buffer: &mut [u8]) -> Result<Read, CallError> {
        self.known(stream)?;
        Ok(self.mux.read(stream, buffer)?)
    }

    pub(super) fn finish(&mut self, stream: StreamId) -> Result<(), CallError> {
        self.known(stream)?;
        Ok(self.mux.finish(stream)?)
    }

    pub(super) fn reset(&mut self, stream: StreamId) {
        if self.known(stream).is_ok() {
            self.mux.reset(stream);
        }
    }

    /// Whether all that there is to put into the channel went out.
    pub(super) fn is_sent(&self) -> bool {
        self.reserved.is_sent() && self.mux.is_sent()
    }

    /// Whether any stream is open, beside the reserved one.
    pub(super) fn in_use(&self) -> bool {
        self.mux.streams().nth(1).is_some()
    }

    /// Whether the other end can be asked to say that it is there.
    pub(super) fn can_ping(&self) -> bool {
        self.mux.check().is_ok()
    }

    /// Asks the other end to say that it is there. Any message of the session's that
    /// it answers with will do.
    pub(super) fn ping(&mut self) {
        self.mux.ping(0);
    }

    /// Tells the other end that they are over.
    pub(super) fn go_away(&mut self) {
        self.mux.go_away();
    }

    /// Takes what the other end says of the messages it takes.
    pub(super) fn takes(&mut self, kinds: &[u8]) {
        self.no_grants = !kinds.contains(&reserved::GRANT);
    }

    pub(super) fn further_grant(&mut self, grant: &str) -> Result<(), CallError> {
        if self.no_grants {
            return Err(CallError::Unsupported);
        }
        if !self.reserved.has_room() {
            return Err(CallError::TooManyGrants);
        }
        match self.reserved.send(reserved::GRANT, grant.as_bytes()) {
            true => Ok(()),
            false => Err(CallError::UnusableGrant),
        }
    }

    /// Answers a further grant, with why it is refused if it is.
    pub(super) fn answer_grant(&mut self, reason: Option<Refusal>) {
        let answer = reason.map(reserved::reason).unwrap_or_default();
        self.reserved.send(reserved::GRANT_ANSWER, &answer);
    }

    /// Refuses a stream that the client named. It is not reset here: that would
    /// reach the client ahead of the reason.
    pub(super) fn refuse(&mut self, stream: StreamId, reason: Refusal) {
        self.untold.insert(stream, Untold::Refused);
        let body = [&stream.0.to_be_bytes()[..], &reserved::reason(reason)].concat();
        self.reserved.send(reserved::REFUSED, &body);
    }

    /// A stream leads to a mapping.
    pub(super) fn leads(&mut self, stream: StreamId, mapping: &str) {
        let open: BTreeSet<_> = self.all().collect();
        self.mappings.retain(|stream, _| open.contains(stream));
        self.mappings.insert(stream, mapping.into());
    }

    /// The streams that lead to a mapping.
    pub(super) fn to(&self, mapping: &str) -> Vec<StreamId> {
        let to = |stream: &StreamId| self.mappings.get(stream).is_some_and(|it| it == mapping);
        self.all().filter(to).collect()
    }

    /// Moves nothing more of a stream, either way, until it is let go.
    pub(super) fn hold(&mut self, stream: StreamId) {
        self.mux.hold(stream);
    }

    /// Moves a stream that was held again.
    pub(super) fn let_go(&mut self, stream: StreamId) {
        self.mux.let_go(stream);
    }

    /// Closes a stream that the agent had let through, whatever its client does. Nothing
    /// more of it goes out, or comes to the driver.
    pub(super) fn close(&mut self, stream: StreamId, reason: Refusal) {
        if self.mux.mute(stream) {
            self.refuse(stream, reason);
        }
    }

    /// Takes the agent's refusal of a stream, with the reason and the stream's mapping.
    pub(super) fn refused(
        &mut self,
        body: &[u8],
    ) -> Result<Option<(Event, Refusal, String)>, Error> {
        let (stream, reason) = body.split_first_chunk().ok_or(Error::Unreadable)?;
        let stream = StreamId(u32::from_be_bytes(*stream));
        let reason = reserved::read_reason(reason)?;
        // One that is over here already was no longer wanted.
        let wanted = self.known(stream).is_ok() && self.mux.reset(stream);
        let mapping = self.mappings.remove(&stream).unwrap_or_default();
        let event = Event::Refused { stream, reason };
        Ok(wanted.then_some((event, reason, mapping)))
    }

    /// Whether a stream is one that the driver was told of.
    fn known(&self, stream: StreamId) -> Result<(), CallError> {
        match self.reserved.is(stream) || self.untold.contains_key(&stream) {
            true => Err(CallError::NoStream),
            false => Ok(()),
        }
    }

    /// The streams that the driver was told of, and that are not over.
    pub(super) fn all(&self) -> impl Iterator<Item = StreamId> {
        let streams = self.mux.streams();
        streams.filter(|stream| self.known(*stream).is_ok())
    }

    /// Nothing more comes out but what was read of a stream before.
    pub(super) fn abandon(&mut self) {
        self.over = true;
    }

    /// Takes bytes that came out of the channel.
    pub(super) fn receive(&mut self, bytes: &[u8]) {
        self.mux.receive(bytes);
    }

    /// Fills the buffer with what there is to put into the channel.
    pub(super) fn transmit(&mut self, buffer: &mut [u8]) -> usize {
        self.reserved.flush(&mut self.mux);
        self.mux.transmit(buffer)
    }

    /// The same under a cap, with no frame that goes out in part.
    pub(super) fn transmit_whole(&mut self, buffer: &mut [u8]) -> usize {
        self.mux.transmit_whole(buffer)
    }

    /// The same of what waits for no cap: the channel's own frames, and the tunnel
    /// layer's own messages.
    pub(super) fn transmit_ahead(&mut self, buffer: &mut [u8]) -> usize {
        self.reserved.flush(&mut self.mux);
        self.mux.transmit_ahead(self.reserved.stream(), buffer)
    }

    /// The next thing that happened. The messages of the reserved stream may be
    /// left for later.
    pub(super) fn next(&mut self, messages: bool) -> Result<Option<Happened>, Error> {
        // What the agent would answer waits while the client does not read answers.
        if self.over || !(self.is_client || self.reserved.has_room()) {
            return Ok(None);
        }
        if messages && let Some(message) = self.reserved.next(&mut self.mux)? {
            return Ok(Some(Happened::Message(message)));
        }
        let event = self.mux.next_event().map_err(|error| match error {
            yamux::Error::GoAway(GoAway::Normal) => Error::Closed,
            error => Error::Streams(error),
        })?;
        let Some(event) = event else {
            return Ok(None);
        };
        let event = match event {
            yamux::Event::Opened(_) if self.is_client => {
                return Err(Error::Violation("a stream that it may not open"));
            }
            yamux::Event::Opened(stream) if !self.reserved.is_open() => {
                self.reserved.opened(stream);
                None
            }
            yamux::Event::Readable(stream) if self.reserved.is(stream) => {
                self.reserved.readable();
                None
            }
            yamux::Event::Writable(stream) if self.reserved.is(stream) => None,
            yamux::Event::Opened(stream) => {
                self.untold.insert(stream, Untold::Naming(Vec::new()));
                None
            }
            yamux::Event::Reset(stream) if self.reserved.is(stream) => {
                return Err(Error::Violation("a reset of the reserved stream"));
            }
            yamux::Event::Reset(stream) if self.untold.remove(&stream).is_some() => None,
            yamux::Event::Readable(stream) => match self.untold.remove(&stream) {
                Some(Untold::Naming(name)) => return Ok(Some(self.name(stream, name))),
                Some(Untold::Refused) => {
                    if self.mux.mute(stream) {
                        self.untold.insert(stream, Untold::Refused);
                    }
                    None
                }
                None => Some(Event::Readable(stream)),
            },
            yamux::Event::Writable(stream) => Some(Event::Writable(stream)),
            yamux::Event::Reset(stream) => Some(Event::Reset(stream)),
            yamux::Event::Pong(_) => None,
        };
        Ok(Some(Happened::Event(event)))
    }

    /// Reads more of the name of a stream's mapping, as far as it came in.
    fn name(&mut self, stream: StreamId, mut name: Vec<u8>) -> Happened {
        loop {
            let length = name.first().map_or(1, |length| 1 + usize::from(*length));
            if !name.is_empty() && name.len() == length {
                name.remove(0);
                return Happened::Named(stream, name);
            }
            let mut buffer = [0; 256];
            match self.mux.read(stream, &mut buffer[..length - name.len()]) {
                Ok(Read::Bytes(count)) => name.extend_from_slice(&buffer[..count]),
                Ok(Read::Waiting) => {
                    self.untold.insert(stream, Untold::Naming(name));
                    return Happened::Event(None);
                }
                // It ended before it was named.
                Ok(Read::Ended) | Err(_) => {
                    self.mux.reset(stream);
                    return Happened::Event(None);
                }
            }
        }
    }
}
