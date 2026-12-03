use std::num::NonZeroU64;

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

    pub const fn get(self) -> u64 {
        self.0.get()
    }
}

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
