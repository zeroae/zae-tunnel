//! Waits that a machine's sleep does not make longer, and the system clock that a session
//! is taken up by.

use std::time::{Duration, SystemTime};

use tokio::time::{Instant, sleep};
use zae_tunnel_core::{UnixMillis, WrongClock};
use zae_tunnel_native::driver;

/// The longest that a wait sleeps at once. A timer does not run while the machine
/// sleeps, so this is how late a wait can end after it wakes.
const STEP: Duration = Duration::from_secs(5);

/// The system clock, as [`driver::clock`] reads it, where a session is taken up.
///
/// A test of this crate's own can have it read wrong, on its own thread. Nothing else can:
/// that is compiled into those tests alone, and nothing of the crate's surface takes a
/// clock, since what the clock reads decides whether a grant still holds (security review,
/// docs/research/2026-12-08-security-review-before-the-first-release.md, findings 7 and 8).
pub(crate) fn system() -> Result<UnixMillis, WrongClock> {
    #[cfg(test)]
    if let Some(wrong) = WRONG_CLOCK.with_borrow(Clone::clone) {
        return Err(wrong);
    }
    driver::clock()
}

#[cfg(test)]
thread_local! {
    /// What the system clock reads where it is wrong, on this test's thread.
    pub(crate) static WRONG_CLOCK: std::cell::RefCell<Option<WrongClock>> =
        const { std::cell::RefCell::new(None) };
}

/// A point in time, by a clock that nobody sets and by one that runs while the machine
/// sleeps.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Moment {
    running: Instant,
    wall: SystemTime,
}

impl Moment {
    pub(crate) fn now() -> Moment {
        Moment {
            running: Instant::now(),
            wall: SystemTime::now(),
        }
    }

    /// The time since then, by the clock that shows more of it.
    pub(crate) fn elapsed(&self) -> Duration {
        let wall = self.wall.elapsed().unwrap_or_default();
        self.running.elapsed().max(wall)
    }
}

/// Waits, and less long than that if the machine sleeps or its clock is set forward.
pub(crate) async fn wait(time: Duration) {
    let began = Moment::now();
    while let Some(left) = time.checked_sub(began.elapsed()).filter(|it| !it.is_zero()) {
        sleep(left.min(STEP)).await;
    }
}

/// How long to wait before another attempt, which is longer after each that failed.
pub(crate) struct Backoff {
    first: Duration,
    attempts: u32,
}

impl Backoff {
    pub(crate) fn new(first: Duration) -> Backoff {
        Backoff { first, attempts: 0 }
    }

    /// After a failure, where `longest` is how long to wait at most.
    pub(crate) fn next(&mut self, longest: Duration) -> Duration {
        let times = 1 << self.attempts.min(16);
        self.attempts += 1;
        (self.first * times).min(longest)
    }

    pub(crate) fn reset(&mut self) {
        self.attempts = 0;
    }
}
