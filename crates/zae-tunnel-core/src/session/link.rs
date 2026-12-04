//! The connection that a session has, and when its driver is asked for another.
//! The times are by the time that has passed.

use crate::backoff;

#[derive(Default)]
pub(super) struct Link {
    up: bool,
    /// When to ask the driver for a connection, if it was not asked.
    ask: Option<u64>,
    /// When the driver was last asked.
    last_ask: Option<u64>,
    /// How long to wait before the driver is asked again.
    wait: u64,
    /// Since when the other end owes an answer, if it owes one.
    owed: Option<u64>,
    /// When the other end was last heard, or the connection began.
    quiet: u64,
    /// When the other end was last heard, whatever connections began since.
    heard: u64,
    /// A connection was dead, and the other end was not heard since.
    silent: bool,
}

impl Link {
    /// Whether there is a connection.
    pub(super) fn is_up(&self) -> bool {
        self.up
    }

    pub(super) fn connected(&mut self, now: u64) {
        self.up = true;
        self.ask = None;
        self.owed = None;
        self.quiet = now;
    }

    /// There is no connection, or none could be opened, so another is to be asked for,
    /// unless it is already.
    pub(super) fn lost(&mut self, now: u64) {
        if self.ask.is_none() {
            self.ask_at(now.saturating_add(self.wait));
        }
    }

    /// Since when the other end owes an answer.
    pub(super) fn owed(&self) -> Option<u64> {
        self.owed
    }

    /// How long to wait before a connection that is as quiet as the dead one before it
    /// is replaced, if it is.
    pub(super) fn wait(&self) -> Option<u64> {
        self.silent.then_some(self.wait)
    }

    /// The connection is dead, so another is to be asked for.
    pub(super) fn died(&mut self, now: u64) {
        self.silent = true;
        self.ask_at(now);
    }

    fn ask_at(&mut self, time: u64) {
        self.up = false;
        self.owed = None;
        // Not twice in a second, however soon connections that work are lost.
        let soonest = self
            .last_ask
            .map_or(0, |at| at.saturating_add(backoff::FIRST));
        self.ask = Some(soonest.max(time));
        self.wait = backoff::longer(self.wait);
    }

    /// The other end was heard, and owes more answers or none.
    pub(super) fn heard(&mut self, now: u64, owes: bool) {
        self.wait = 0;
        self.silent = false;
        self.quiet = now;
        self.heard = now;
        self.owed = (owes && self.up).then_some(now);
    }

    /// Something was sent that the other end answers.
    pub(super) fn sent(&mut self, now: u64) {
        self.owed.get_or_insert(now);
    }

    /// Nothing is to be sent, and so nothing is owed.
    pub(super) fn paused(&mut self) {
        self.owed = None;
    }

    /// Since when the other end is quiet, where it owes nothing.
    pub(super) fn quiet(&self) -> Option<u64> {
        (self.up && self.owed.is_none()).then_some(self.quiet)
    }

    /// When the other end was last heard.
    pub(super) fn heard_at(&self) -> u64 {
        self.heard
    }

    /// When the driver is to be asked for a connection.
    pub(super) fn due(&self) -> Option<u64> {
        self.ask
    }

    /// Whether the driver is to be asked now, which it then was.
    pub(super) fn ask(&mut self, now: u64) -> bool {
        let due = self.ask.is_some_and(|at| at <= now);
        if due {
            self.ask = None;
            self.last_ask = Some(now);
        }
        due
    }
}
