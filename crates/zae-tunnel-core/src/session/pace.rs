//! When an end may send more, under its rate cap. The times are by the time that has
//! passed.

use std::num::NonZeroU64;

/// How much of the time in which nothing was sent may be made up for at once, in
/// milliseconds. A driver calls some milliseconds late.
pub const ALLOWANCE: u64 = 100;

/// How many times a second an end sends at its cap, at least, where messages that small
/// carry any bytes to speak of. It is what another stream's bytes wait for.
pub const TURNS: u64 = 20;

/// The payload of the smallest messages that are cut so.
const SMALL: u64 = 1024;

const NANOS: u64 = 1_000_000;

pub(super) struct Pace {
    cap: Option<NonZeroU64>,
    /// When all that was sent is paid for, in nanoseconds.
    paid: u64,
}

impl Pace {
    pub(super) fn new(cap: Option<NonZeroU64>) -> Pace {
        Pace { cap, paid: 0 }
    }

    pub(super) fn set(&mut self, cap: Option<NonZeroU64>, now: u64) {
        if cap != self.cap {
            self.cap = cap;
            // What is left to wait for is by the old one, and still waited for. With no
            // cap nothing is owed, and what is sent is not counted, so a cap set again
            // owes nothing from before.
            if cap.is_none() {
                self.paid = self.paid.min(now.saturating_mul(NANOS));
            }
        }
    }

    pub(super) fn is_capped(&self) -> bool {
        self.cap.is_some()
    }

    /// The most bytes to send as one message.
    pub(super) fn piece(&self) -> u64 {
        self.cap
            .map_or(u64::MAX, |cap| (cap.get() / TURNS).max(SMALL))
    }

    /// Bytes are sent.
    pub(super) fn spend(&mut self, bytes: usize, now: u64) {
        let Some(cap) = self.cap else {
            return;
        };
        let earliest = now.saturating_sub(ALLOWANCE).saturating_mul(NANOS);
        let nanos = bytes as u128 * 1000 * u128::from(NANOS) / u128::from(cap.get());
        let nanos = u64::try_from(nanos).unwrap_or(u64::MAX);
        self.paid = self.paid.max(earliest).saturating_add(nanos);
    }

    /// When more may be sent, if that is not now.
    pub(super) fn due(&self, now: u64) -> Option<u64> {
        let due = self.paid.div_ceil(NANOS);
        (self.is_capped() && due > now).then_some(due)
    }
}
