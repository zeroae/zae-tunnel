//! The rate cap of a client, and of the sessions that it uses.
//!
//! A session that several clients use has the lowest of their caps: none of them sends
//! more than its person asked for.

use std::{
    num::NonZeroU64,
    sync::{Arc, Mutex, PoisonError, Weak},
};

use zae_tunnel_native::driver::Link;

use crate::{Client, session::Session};

/// A client's cap. Its streams keep it for as long as they last.
#[derive(Debug, Default)]
pub(crate) struct RateCap {
    number: Mutex<Option<NonZeroU64>>,
    /// The sessions that it is for.
    sessions: Mutex<Vec<Weak<Session>>>,
}

/// The caps of those that use a session.
#[derive(Debug, Default)]
pub(crate) struct RateCaps(Mutex<Vec<Weak<RateCap>>>);

impl RateCap {
    /// It is for this session too.
    pub(crate) fn applies_to(self: &Arc<RateCap>, session: &Arc<Session>) {
        let new = {
            let mut caps = locked(&session.rate_caps.0);
            let cap = Arc::downgrade(self);
            let new = !caps.iter().any(|known| known.ptr_eq(&cap));
            if new {
                caps.push(cap);
            }
            new
        };
        if new {
            let mut sessions = locked(&self.sessions);
            sessions.retain(|known| known.strong_count() > 0);
            sessions.push(Arc::downgrade(session));
            drop(sessions);
            session.cap();
        }
    }

    fn set(&self, number: Option<NonZeroU64>) {
        *locked(&self.number) = number;
        self.apply();
    }

    fn apply(&self) {
        let sessions = locked(&self.sessions).clone();
        for session in sessions.iter().filter_map(Weak::upgrade) {
            session.cap();
        }
    }
}

impl Drop for RateCap {
    fn drop(&mut self) {
        self.apply();
    }
}

impl RateCaps {
    /// Has a session's link send at the lowest of them.
    pub(crate) fn cap(&self, link: &Link) {
        // They are let go of after the lock, since the last of one's takes it.
        let caps: Vec<Arc<RateCap>>;
        let mut known = locked(&self.0);
        known.retain(|cap| cap.strong_count() > 0);
        caps = known.iter().filter_map(Weak::upgrade).collect();
        let numbers = caps.iter().filter_map(|cap| *locked(&cap.number));
        link.rate_cap(numbers.min());
    }
}

impl Client {
    /// Sends no more than this many bytes a second in each of its sessions from now on, or
    /// as much as it can: there is no cap by default. It is for what goes to the device. What
    /// the device sends is under a cap of the device's own.
    ///
    /// Where several clients share a session, it has the lowest of their caps. A client's
    /// counts until the client is dropped, and its last stream.
    pub fn set_rate_cap(&self, bytes_per_second: Option<NonZeroU64>) {
        self.0.rate_cap.set(bytes_per_second);
    }
}

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
