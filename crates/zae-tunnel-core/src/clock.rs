use std::{fmt, num::NonZeroU64};

/// Unix time in milliseconds, as a driver passes it with every call.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct UnixMillis(NonZeroU64);

impl UnixMillis {
    /// `None` for a time of zero, which no clock gives. A message dated with it
    /// is ignored, and AWS's service closes the session some seconds later.
    pub const fn new(millis: u64) -> Option<UnixMillis> {
        match NonZeroU64::new(millis) {
            Some(millis) => Some(UnixMillis(millis)),
            None => None,
        }
    }

    /// 2026-12-01T00:00:00Z, before the first release: the earliest time that a clock
    /// that is right reads.
    pub const EARLIEST: UnixMillis = UnixMillis(NonZeroU64::new(1_796_083_200_000).unwrap());

    /// What a clock reads, as a binding takes it: `None` for a time before
    /// [`UnixMillis::EARLIEST`]. Such a clock is wrong, as one that a missing battery
    /// reset is. A core given it dates its messages so, and AWS's service closed a
    /// session whose messages were dated 1970 (ADR-0001-004); its agent would take a grant
    /// that expired since as one that holds (security review,
    /// docs/research/2026-12-08-security-review-before-the-first-release.md, finding 8).
    pub const fn of_clock(millis: u64) -> Option<UnixMillis> {
        if millis < UnixMillis::EARLIEST.get() {
            return None;
        }
        UnixMillis::new(millis)
    }

    pub const fn get(self) -> u64 {
        self.0.get()
    }
}

/// A clock that reads a time before [`UnixMillis::EARLIEST`]: which clock, and what it
/// read. Every binding refuses such a clock with it, rather than give the time to a core.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WrongClock {
    clock: &'static str,
    read: String,
}

impl WrongClock {
    /// The clock, by the name its user knows it by, and what it read.
    pub fn new(clock: &'static str, read: impl fmt::Display) -> WrongClock {
        let read = read.to_string();
        WrongClock { clock, read }
    }
}

impl fmt::Display for WrongClock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let WrongClock { clock, read } = self;
        write!(
            f,
            "{clock} reads {read}, before {} ms since 1970, 2026-12-01, the earliest time that \
             a clock that is right reads: set it right",
            UnixMillis::EARLIEST.get(),
        )
    }
}

impl std::error::Error for WrongClock {}

/// The time of a core: what its driver passed, and how much of it has passed.
/// A step backwards is no time passed.
#[derive(Default)]
pub(crate) struct Clock {
    last: u64,
    latest: u64,
    elapsed: u64,
}

impl Clock {
    pub(crate) fn set(&mut self, now: UnixMillis) {
        // No time passes before the first call.
        if self.last != 0 {
            let passed = now.get().saturating_sub(self.last);
            self.elapsed = self.elapsed.saturating_add(passed);
        }
        self.last = now.get();
        self.latest = self.latest.max(self.last);
    }

    /// The date, in Unix milliseconds. After a step backwards it waits for the
    /// time to come back to it.
    pub(crate) fn date(&self) -> u64 {
        self.latest
    }

    /// How many milliseconds have passed, for what is to be timed.
    pub(crate) fn elapsed(&self) -> u64 {
        self.elapsed
    }

    /// When this many milliseconds will have passed, as the driver's clock is now.
    pub(crate) fn when(&self, elapsed: u64) -> UnixMillis {
        let left = elapsed.saturating_sub(self.elapsed);
        let when = NonZeroU64::new(self.last.saturating_add(left));
        UnixMillis(when.unwrap_or(NonZeroU64::MIN))
    }
}
