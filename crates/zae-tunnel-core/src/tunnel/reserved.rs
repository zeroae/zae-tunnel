//! The messages of the tunnel layer's own, on the reserved stream (ADR-0001-004,
//! decision 7), which is the first that the client opens. Each has its type before
//! it, as one byte, and its length, as two, the first the more significant. So no
//! message is of 64 KiB.

use super::Error;
use crate::{
    grant::Refusal,
    yamux::{Multiplexer, Read, StreamId},
};

/// Which types of message an end takes, one byte for each. Each end says so when
/// the channel opens, so that the other sends nothing that would be passed over.
pub(super) const SUPPORTS: u8 = 1;

/// A further grant of the client's, as the broker signed it.
pub(super) const GRANT: u8 = 2;

/// The agent's answer to a further grant, which it gives in their order: nothing,
/// or why it refuses the grant.
pub(super) const GRANT_ANSWER: u8 = 3;

/// The agent refuses a stream. The stream's id, as four bytes, and why.
pub(super) const REFUSED: u8 = 4;

const HEADER: usize = 3;

/// The bytes at which what waits to go out is too much for more.
const UNSENT: usize = 64 * 1024;

/// A reason, as it is said to a client that is refused.
pub(super) fn reason(reason: Refusal) -> Vec<u8> {
    serde_json::to_vec(&reason).expect("a reason has a JSON form")
}

pub(super) fn read_reason(reason: &[u8]) -> Result<Refusal, Error> {
    serde_json::from_slice(reason).map_err(|_| Error::Unreadable)
}

/// A type, and what came with it.
pub(super) type Message = (u8, Vec<u8>);

#[derive(Default)]
pub(super) struct Reserved {
    /// Once it is open.
    stream: Option<StreamId>,
    /// What came in of a message that is not whole.
    partial: Vec<u8>,
    /// More may have come in.
    unread: bool,
    unsent: Vec<u8>,
}

impl Reserved {
    pub(super) fn opened(&mut self, stream: StreamId) {
        self.stream = Some(stream);
    }

    pub(super) fn is_open(&self) -> bool {
        self.stream.is_some()
    }

    pub(super) fn stream(&self) -> Option<StreamId> {
        self.stream
    }

    pub(super) fn is(&self, stream: StreamId) -> bool {
        self.stream == Some(stream)
    }

    pub(super) fn readable(&mut self) {
        self.unread = true;
    }

    /// Whether another message can wait to go out.
    pub(super) fn has_room(&self) -> bool {
        self.unsent.len() < UNSENT
    }

    pub(super) fn is_sent(&self) -> bool {
        self.unsent.is_empty()
    }

    /// Sends a message, unless it is too long.
    pub(super) fn send(&mut self, kind: u8, body: &[u8]) -> bool {
        let Ok(length) = u16::try_from(body.len()) else {
            return false;
        };
        self.unsent.push(kind);
        self.unsent.extend_from_slice(&length.to_be_bytes());
        self.unsent.extend_from_slice(body);
        true
    }

    pub(super) fn flush(&mut self, mux: &mut Multiplexer) {
        if let Some(stream) = self.stream
            && !self.unsent.is_empty()
            && let Ok(count) = mux.write(stream, &self.unsent)
        {
            self.unsent.drain(..count);
        }
    }

    /// The next message that came in whole.
    pub(super) fn next(&mut self, mux: &mut Multiplexer) -> Result<Option<Message>, Error> {
        let Some(stream) = self.stream else {
            return Ok(None);
        };
        loop {
            let length = match self.partial[..] {
                [_, high, low, ..] => HEADER + usize::from(u16::from_be_bytes([high, low])),
                _ => HEADER,
            };
            let count = self.partial.len();
            if count >= HEADER && count == length {
                let body = self.partial.split_off(HEADER);
                let kind = self.partial[0];
                self.partial.clear();
                return Ok(Some((kind, body)));
            }
            if !self.unread {
                return Ok(None);
            }
            self.partial.resize(length, 0);
            let read = mux.read(stream, &mut self.partial[count..]);
            let more = match read {
                Ok(Read::Bytes(more)) => more,
                Ok(Read::Ended) => return Err(Error::Violation("an end of the reserved stream")),
                // Why the streams are over is their next event.
                Ok(Read::Waiting) | Err(_) => {
                    self.unread = false;
                    0
                }
            };
            self.partial.truncate(count + more);
        }
    }
}
