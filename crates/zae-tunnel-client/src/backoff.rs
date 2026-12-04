//! How long a client waits before it starts another session to a tunnel.

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use tokio::time::sleep;
use zae_tunnel_core::{Backoff, UnixMillis};
use zae_tunnel_native::driver::now;
use zae_tunnel_types::TunnelName;

/// The longest that a wait sleeps at once. A timer does not run while the machine
/// sleeps, so this is how late a wait can end after it wakes.
const STEP: Duration = Duration::from_secs(5);

/// How many there are before those that nobody waits for make room.
const MANY: usize = 1024;

/// The wait before the next session to a tunnel, which outlives the sessions.
#[derive(Clone, Default)]
pub(crate) struct Turn(Arc<Mutex<Backoff>>);

impl Turn {
    /// Waits until a session may be started, and says whether there was anything to wait
    /// for.
    pub(crate) async fn come(&self) -> bool {
        let mut waited = false;
        loop {
            let next = self.backoff().next(now());
            let Some(next) = next else {
                return waited;
            };
            waited = true;
            wait_until(next).await;
        }
    }

    /// A session opened.
    pub(crate) fn opened(&self) {
        self.backoff().opened(now());
    }

    /// It ended, or could not be started.
    pub(crate) fn ended(&self) {
        self.backoff().ended(now());
    }

    fn backoff(&self) -> MutexGuard<'_, Backoff> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Waits until a time.
pub(crate) async fn wait_until(at: UnixMillis) {
    while let Some(left) = at.get().checked_sub(now().get()).filter(|left| *left > 0) {
        sleep(STEP.min(Duration::from_millis(left))).await;
    }
}

/// Whose a tunnel is: the broker, the person and the tunnel's name.
pub(crate) type Whose = (String, String, TunnelName);

/// The turn of a person, whichever of the process's clients starts the session.
pub(crate) fn turn_of(whose: Whose) -> Turn {
    static TURNS: LazyLock<Mutex<HashMap<Whose, Turn>>> = LazyLock::new(Mutex::default);
    let mut all = TURNS.lock().unwrap_or_else(PoisonError::into_inner);
    if all.len() >= MANY {
        all.retain(|_, turn| {
            Arc::strong_count(&turn.0) > 1 || turn.backoff().next(now()).is_some()
        });
    }
    all.entry(whose).or_default().clone()
}
