//! The messages of the stream that an end sends, from the time they are made to
//! the time they are acknowledged.

use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroU16,
};

use bytes::Bytes;

/// The bytes that full messages carry past the highest number acknowledged.
const WINDOW: i64 = 1 << 20;

/// The bytes at which what is not acknowledged is too much for more.
const KEPT: usize = 16 << 20;

/// How long a message is unacknowledged before it is sent again, in
/// milliseconds. When it was sooner, AWS's service closed the channels.
const RESEND: u64 = 500;

/// The most messages that are sent again in so many milliseconds.
const BURST: u32 = 256;
const BURST_TIME: u64 = 100;

struct Kept {
    message: Bytes,
    /// When it was last sent, if it was.
    sent: Option<Sent>,
}

/// By the order in which messages are sent again: those that were not yet, and
/// then the one that has waited longest.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
struct Sent {
    again: bool,
    /// By the time that has passed.
    at: u64,
    sequence: i64,
}

impl Sent {
    fn due(&self) -> u64 {
        self.at.saturating_add(RESEND)
    }
}

/// How many messages of a size are made past the highest number acknowledged.
fn window(message_size: NonZeroU16) -> i64 {
    (WINDOW / i64::from(message_size.get())).max(1)
}

pub(super) struct Sending {
    /// How many messages may be made past the highest number acknowledged.
    window: i64,
    /// The most messages that the other end keeps before their turn, where that is
    /// known.
    early: Option<usize>,
    /// The highest number acknowledged, or the one before the first.
    highest: i64,
    /// The number of the next message to be made.
    next: i64,
    /// The number of the first message that was never sent.
    unsent: i64,
    paused: bool,
    /// What is not acknowledged.
    kept: BTreeMap<i64, Kept>,
    bytes: usize,
    /// What was sent of it.
    sent: BTreeSet<Sent>,
    /// When the other end was last heard to get anything, by the time that has
    /// passed.
    heard: u64,
    /// When messages were last begun to be sent again, and how many were since.
    burst: (u64, u32),
}

impl Sending {
    pub(super) fn new(message_size: NonZeroU16, early: Option<usize>) -> Sending {
        Sending {
            window: window(message_size),
            early,
            highest: -1,
            next: 0,
            unsent: 0,
            paused: false,
            kept: BTreeMap::new(),
            bytes: 0,
            sent: BTreeSet::new(),
            heard: 0,
            burst: (0, 0),
        }
    }

    /// The most bytes that a message carries, from here on.
    pub(super) fn resize(&mut self, message_size: NonZeroU16) {
        self.window = window(message_size);
    }

    /// Whether there is room for another message. The window is not counted from
    /// what is not acknowledged: AWS's client never acknowledges some of what it
    /// got.
    pub(super) fn has_room(&self) -> bool {
        self.next - 1 - self.highest < self.window && self.bytes < KEPT
    }

    /// Whether there is anything that was sent and is not acknowledged.
    pub(super) fn is_waiting(&self) -> bool {
        !self.sent.is_empty()
    }

    /// Whether there is nothing that is not acknowledged.
    pub(super) fn is_empty(&self) -> bool {
        self.kept.is_empty()
    }

    /// Whether nothing is to be sent for now.
    pub(super) fn is_paused(&self) -> bool {
        self.paused
    }

    /// The number of the next message.
    pub(super) fn next(&self) -> i64 {
        self.next
    }

    /// Takes the next message.
    pub(super) fn push(&mut self, message: Bytes) {
        self.bytes += message.len();
        let kept = Kept {
            message,
            sent: None,
        };
        self.kept.insert(self.next, kept);
        self.next += 1;
    }

    /// Nothing is to be sent for now, or it is to be again.
    pub(super) fn pause(&mut self, paused: bool) {
        self.paused = paused;
    }

    /// The other end may get what it did not, from this time.
    pub(super) fn heard(&mut self, now: u64) {
        self.heard = now;
    }

    /// The message to send at a time, and whether it was sent before. One that was may
    /// be sent `again` or not.
    pub(super) fn transmit(&mut self, now: u64, again: bool) -> Option<(Bytes, bool)> {
        if self.paused {
            return None;
        }
        let late = self.late().filter(|_| again && self.due() <= Some(now));
        let sequence = match late {
            Some(sent) => {
                self.sent.remove(&sent);
                if now - self.burst.0 >= BURST_TIME {
                    self.burst = (now, 0);
                }
                self.burst.1 += 1;
                sent.sequence
            }
            None if self.unsent < self.next => {
                self.unsent += 1;
                self.unsent - 1
            }
            None => return None,
        };
        let kept = self.kept.get_mut(&sequence)?;
        let sent = Sent {
            again: late.is_some(),
            at: now,
            sequence,
        };
        kept.sent = Some(sent);
        self.sent.insert(sent);
        Some((kept.message.clone(), late.is_some()))
    }

    /// When there is a message to send again.
    pub(super) fn due(&self) -> Option<u64> {
        if self.paused {
            return None;
        }
        let due = self.late()?.due();
        match self.burst {
            (began, BURST..) => Some(due.max(began.saturating_add(BURST_TIME))),
            _ => Some(due),
        }
    }

    /// The message to send again next, when it is due. Where nothing is heard from
    /// the other end, it is one message and not all of them: the end may be away,
    /// or have no room.
    fn late(&self) -> Option<Sent> {
        let first = self.sent.first().filter(|sent| !sent.again);
        let again = Sent {
            again: true,
            at: 0,
            sequence: 0,
        };
        let again = self.sent.range(again..).next();
        let again = again.filter(|sent| sent.at <= self.heard);
        let lowest = self.kept.values().next();
        let lowest = lowest.and_then(|kept| kept.sent.as_ref());
        let late = [first, again, lowest].into_iter().flatten();
        late.min_by_key(|sent| sent.due()).copied()
    }

    /// A message was acknowledged. One that was not sent was not, whatever the
    /// other end says.
    pub(super) fn acknowledged(&mut self, sequence: i64, now: u64) {
        if sequence >= self.unsent || !self.kept.contains_key(&sequence) {
            return;
        }
        self.forget(sequence);
        self.highest = self.highest.max(sequence);
        self.heard = now;
        while let Some(taken) = self.taken() {
            self.forget(taken);
        }
    }

    /// The lowest message that is not acknowledged, where the other end has it all
    /// the same: more after it are acknowledged than the end keeps before their
    /// turn.
    fn taken(&self) -> Option<i64> {
        let lowest = *self.kept.keys().next()?;
        let after = usize::try_from(self.unsent - 1 - lowest).ok()?;
        let unacknowledged = self.sent.len().checked_sub(1)?;
        (after - unacknowledged > self.early?).then_some(lowest)
    }

    fn forget(&mut self, sequence: i64) {
        let Some(kept) = self.kept.remove(&sequence) else {
            return;
        };
        self.bytes -= kept.message.len();
        if let Some(sent) = kept.sent {
            self.sent.remove(&sent);
        }
    }

    /// Nothing is to be sent any more.
    pub(super) fn clear(&mut self) {
        self.unsent = self.next;
        self.kept.clear();
        self.bytes = 0;
        self.sent.clear();
    }
}
