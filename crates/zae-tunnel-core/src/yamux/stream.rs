//! One stream.

use std::collections::VecDeque;

/// The window a stream starts with, at both ends (the specification's "Flow
/// Control").
pub(super) const FIRST_WINDOW: u32 = 256 * 1024;

/// Whether a stream is there for its caller and its peer.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Phase {
    Live,
    /// This end reset it, and a frame that says so has not gone out.
    ResetHere,
    /// The peer reset it, and the event has not been taken.
    ResetByPeer,
}

pub(super) struct Stream {
    pub(super) phase: Phase,
    /// What came in and was not read yet.
    pub(super) unread: VecDeque<u8>,
    /// How much the peer may send ahead of what is read.
    pub(super) window: u32,
    /// How much more the peer may send.
    pub(super) receive_window: u32,
    /// How much more the peer takes.
    pub(super) send_window: u32,
    /// What waits to go out.
    pub(super) unsent: VecDeque<u8>,
    /// This end's app sends no more.
    pub(super) finished: bool,
    /// A frame that says so went out.
    pub(super) fin_sent: bool,
    /// The peer sends no more.
    pub(super) peer_finished: bool,
    /// The caller has read all of it, and the end.
    pub(super) end_read: bool,
    /// The flag its first frame carries, until that went out.
    pub(super) opening: u16,
    /// It is in the queue of streams whose headers wait to go out.
    pub(super) in_control: bool,
    /// It is in the queue of streams whose bytes wait to go out.
    pub(super) in_data: bool,
    /// It is in the queue of streams with events.
    pub(super) in_events: bool,
    pub(super) opened: bool,
    pub(super) readable: bool,
    pub(super) writable: bool,
    /// A write was cut short, and no event has said that there is room.
    pub(super) blocked: bool,
    /// Nothing of it moves, either way, until it is let go.
    pub(super) held: bool,
}

impl Stream {
    pub(super) fn new(opening: u16) -> Stream {
        Stream {
            phase: Phase::Live,
            unread: VecDeque::new(),
            window: FIRST_WINDOW,
            receive_window: FIRST_WINDOW,
            send_window: FIRST_WINDOW,
            unsent: VecDeque::new(),
            finished: false,
            fin_sent: false,
            peer_finished: false,
            end_read: false,
            opening,
            in_control: false,
            in_data: false,
            in_events: false,
            opened: false,
            readable: false,
            writable: false,
            blocked: false,
            held: false,
        }
    }

    /// Whether a data frame can go out.
    pub(super) fn has_data(&self) -> bool {
        if self.held {
            return false;
        }
        match self.unsent.is_empty() {
            true => self.finished && !self.fin_sent,
            false => self.send_window > 0,
        }
    }

    /// Whether all that its caller gave it went out.
    pub(super) fn is_sent(&self) -> bool {
        self.unsent.is_empty() && self.finished == self.fin_sent
    }

    /// How much more than it may the peer could send, with a whole window.
    pub(super) fn window_read(&self) -> u32 {
        match self.peer_finished {
            true => 0,
            // What is unread was inside the window, so it fits.
            false => self.window - self.receive_window - self.unread.len() as u32,
        }
    }

    /// Gives up what it holds.
    pub(super) fn reset(&mut self, phase: Phase) {
        self.phase = phase;
        self.mute();
    }

    /// Gives up what it holds, and sends no more.
    pub(super) fn mute(&mut self) {
        self.unread = VecDeque::new();
        self.unsent = VecDeque::new();
        self.finished = self.fin_sent;
        self.readable = false;
        self.writable = false;
        self.held = false;
    }

    /// Whether both ends are done with it.
    pub(super) fn is_over(&self) -> bool {
        self.fin_sent && self.end_read
    }
}
