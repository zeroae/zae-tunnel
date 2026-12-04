//! What a client's core knows of a grant that its agent holds.

use super::agent::ran_out;
use crate::clock::Clock;

/// The least that a client waits before it asks for a fresh grant, in milliseconds, and
/// what it waits where no time is left for that. Then its clock may be wrong, and each
/// grant look as if it had run out.
const LEAST: u64 = 1_000;
const RETRY: u64 = 10_000;

pub(super) struct Given {
    /// When it runs out, in Unix seconds.
    expires: u64,
    /// When a fresh one is due, by the time that has passed. `None` where that went by with
    /// no stream open, so that the next one needs it.
    due: Option<u64>,
}

impl Given {
    /// One that the agent took now. A fresh one is due once half the time it has left is
    /// over, which leaves the other half for the broker to be reached in.
    pub(super) fn new(expires: u64, clock: &Clock) -> Given {
        let mut given = Given { expires, due: None };
        given.wait(clock);
        given
    }

    pub(super) fn expires(&self) -> u64 {
        self.expires
    }

    pub(super) fn ran_out(&self, clock: &Clock) -> bool {
        ran_out(self.expires, clock.date())
    }

    pub(super) fn due(&self) -> Option<u64> {
        self.due
    }

    pub(super) fn is_due(&self, clock: &Clock) -> bool {
        self.due.is_some_and(|due| due <= clock.elapsed())
    }

    /// A fresh one was asked for, and is again once half the time left is over.
    pub(super) fn wait(&mut self, clock: &Clock) {
        let left = self.expires.saturating_mul(1000);
        let half = left.saturating_sub(clock.date()) / 2;
        let wait = if half < LEAST { RETRY } else { half };
        self.due = Some(clock.elapsed().saturating_add(wait));
    }

    /// No stream uses it.
    pub(super) fn rest(&mut self) {
        self.due = None;
    }

    /// A stream uses it.
    pub(super) fn wake(&mut self, clock: &Clock) {
        self.due.get_or_insert(clock.elapsed());
    }
}
