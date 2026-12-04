//! The messages of the stream that an end receives, from the time they come in to
//! the time they are read.

use std::collections::{BTreeMap, VecDeque};

use bytes::Bytes;

use super::message::Received;

/// The most messages that are kept before their turn, as many as AWS's client
/// keeps.
pub(super) const EARLY: usize = 10_000;

/// The most bytes of all that is kept.
const KEPT: usize = 16 << 20;

/// The bytes at which what waits to be read is too much for more to come.
const UNREAD: usize = 1 << 20;

/// What a message carries, once it is its turn.
pub(super) enum Unread {
    Bytes(Bytes),
    Flag(u32),
}

#[derive(Default)]
pub(super) struct Receiving {
    /// The number of the next message.
    expected: i64,
    /// What came in before its turn.
    early: BTreeMap<i64, Received>,
    /// What waits to be read, and the bytes that each keeps.
    unread: VecDeque<(Unread, usize)>,
    early_bytes: usize,
    unread_bytes: usize,
}

impl Receiving {
    /// Takes a message, unless there is no room for it. One that came in already
    /// is taken once.
    pub(super) fn push(&mut self, message: Received) -> bool {
        let sequence = message.sequence();
        if sequence < self.expected || self.early.contains_key(&sequence) {
            return true;
        }
        let kept = self.early_bytes + self.unread_bytes + message.len();
        // The message whose turn it is lets the others go, so only what waits to
        // be read can keep it out.
        let room = self.unread_bytes < UNREAD
            && (sequence == self.expected || self.early.len() < EARLY && kept <= KEPT);
        if room {
            self.early_bytes += message.len();
            self.early.insert(sequence, message);
        }
        room
    }

    /// The message whose turn it is.
    pub(super) fn next(&mut self) -> Option<Received> {
        let message = self.early.remove(&self.expected)?;
        self.early_bytes -= message.len();
        self.expected += 1;
        Some(message)
    }

    /// What a message carries waits to be read.
    pub(super) fn keep(&mut self, message: Received) {
        let length = message.len();
        let unread = match message.flag() {
            Some(flag) => Unread::Flag(flag),
            None => Unread::Bytes(message.payload),
        };
        self.unread_bytes += length;
        self.unread.push_back((unread, length));
    }

    /// What waits to be read, in order.
    pub(super) fn unread(&self) -> impl Iterator<Item = &Unread> {
        self.unread.iter().map(|(unread, _)| unread)
    }

    pub(super) fn read(&mut self) -> Option<Unread> {
        let (unread, length) = self.unread.pop_front()?;
        self.unread_bytes -= length;
        Some(unread)
    }

    /// Nothing but what waits to be read is wanted any more.
    pub(super) fn close(&mut self) {
        self.early.clear();
        self.early_bytes = 0;
    }
}
