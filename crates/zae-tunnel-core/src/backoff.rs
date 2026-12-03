use crate::{UnixMillis, clock::Clock};

/// The first wait, in milliseconds, and the longest. A session that lasts as long as
/// the longest is none to be slow after.
pub(crate) const FIRST: u64 = 1_000;
const LONGEST: u64 = 60_000;

/// The wait after this one.
pub(crate) fn longer(wait: u64) -> u64 {
    wait.saturating_mul(2).clamp(FIRST, LONGEST)
}

/// How long a driver waits before it starts another session. Each start costs money,
/// so after one that failed, or a session that lasted less than a minute, the wait
/// doubles, from a second to a minute.
///
/// A driver has one for each tunnel it starts sessions to, and it outlives them:
///
/// ```
/// use zae_tunnel_core::{Backoff, UnixMillis};
///
/// let mut backoff = Backoff::default();
/// let now = UnixMillis::new(1_764_633_600_000).unwrap();
/// assert_eq!(backoff.next(now), None);
///
/// // A session opened, and ended at once.
/// backoff.opened(now);
/// backoff.ended(now);
/// assert_eq!(backoff.next(now), UnixMillis::new(1_764_633_601_000));
/// ```
#[derive(Default)]
pub struct Backoff {
    clock: Clock,
    /// When the session that there is opened, by the time that has passed.
    opened: Option<u64>,
    wait: u64,
    /// When the wait is over, by the time that has passed.
    until: u64,
}

impl Backoff {
    /// When another session may be started, where that is not now.
    pub fn next(&mut self, now: UnixMillis) -> Option<UnixMillis> {
        self.clock.set(now);
        let waits = self.clock.elapsed() < self.until;
        waits.then(|| self.clock.when(self.until))
    }

    /// The session opened, as [`Event::Open`](crate::tunnel::Event::Open) says.
    pub fn opened(&mut self, now: UnixMillis) {
        self.clock.set(now);
        self.opened = Some(self.clock.elapsed());
    }

    /// The session ended, or could not be started.
    pub fn ended(&mut self, now: UnixMillis) {
        self.clock.set(now);
        let now = self.clock.elapsed();
        self.wait = match self.opened.take() {
            Some(opened) if now - opened >= LONGEST => 0,
            _ => longer(self.wait),
        };
        self.until = now.saturating_add(self.wait);
    }
}
