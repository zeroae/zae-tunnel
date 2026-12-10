//! What a client keeps of a session, and how it lets it go.

use std::{
    fmt,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, Weak,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use tokio::{runtime::Handle, sync::watch, time::timeout};
use zae_tunnel_core::UnixMillis;
use zae_tunnel_native::driver::now;

use crate::{Client, Inner, backoff::wait_until, caller::Caller, session::Session};

/// How long a client that closes waits for its sessions to have ended.
const CLOSING: Duration = Duration::from_secs(10);

/// What is known of a session by who has it and by what carries it.
pub(crate) struct Life {
    /// How many clients keep it.
    keepers: AtomicUsize,
    /// It has ended, and the broker was told where it could be.
    over: watch::Sender<bool>,
    /// The clients of the person's that have held it, the latest last.
    holders: Mutex<Vec<Holder>>,
}

/// A client of the person's that has held a session.
struct Holder {
    caller: Arc<Caller>,
    /// How much it holds it now: once as it keeps it, and once for each stream.
    holds: usize,
}

impl Life {
    /// What is known of a session that a client starts.
    pub(crate) fn new(starter: Arc<Caller>) -> Arc<Life> {
        Arc::new(Life {
            keepers: AtomicUsize::new(0),
            over: watch::channel(false).0,
            holders: Mutex::new(vec![Holder {
                caller: starter,
                holds: 0,
            }]),
        })
    }

    /// A client keeps it, or opens a stream of it.
    pub(crate) fn held_by(&self, caller: &Arc<Caller>) {
        self.count(caller, |holds| holds + 1);
    }

    /// A client lets go of it, or a stream of it ends.
    pub(crate) fn let_go_by(&self, caller: &Arc<Caller>) {
        self.count(caller, |holds| holds.saturating_sub(1));
    }

    /// Changes how much a client holds it, which makes the client the latest to have.
    fn count(&self, caller: &Arc<Caller>, change: impl FnOnce(usize) -> usize) {
        let mut holders = self.holders.lock().unwrap_or_else(PoisonError::into_inner);
        let at = holders
            .iter()
            .position(|it| Arc::ptr_eq(&it.caller, caller));
        let mut holder = match at {
            Some(at) => holders.remove(at),
            None => Holder {
                caller: caller.clone(),
                holds: 0,
            },
        };
        holder.holds = change(holder.holds);
        holders.push(holder);
    }

    /// Those who call the broker for it, each in turn until one is answered: the clients
    /// that hold it now, and then those that held it, the latest first. The one that
    /// started it may be closed, or signed out, while another goes on with it.
    pub(crate) fn callers(&self) -> Vec<Arc<Caller>> {
        let holders = self.holders.lock().unwrap_or_else(PoisonError::into_inner);
        let latest = holders.iter().rev();
        let (now, before): (Vec<_>, Vec<_>) = latest.partition(|it| it.holds > 0);
        let callers = now.into_iter().chain(before);
        callers.map(|it| it.caller.clone()).collect()
    }
}

/// What carries a session has this, and lets it go when the session is over.
pub(crate) struct Alive(pub(crate) Arc<Life>);

impl Drop for Alive {
    fn drop(&mut self) {
        self.0.over.send_replace(true);
    }
}

/// A session that a client keeps, until it was used by nobody for too long.
pub(crate) struct Kept {
    state: Mutex<State>,
    life: Arc<Life>,
    /// The client's, which calls the broker for the session.
    caller: Arc<Caller>,
    idle_limit: Option<Duration>,
    runtime: Handle,
}

struct State {
    /// `None` once it was let go.
    session: Option<Arc<Session>>,
    /// How many of the client's streams there are, and how many there ever were.
    uses: usize,
    used: u64,
}

impl Kept {
    /// Whether it can be used again.
    pub(crate) fn goes_on(&self) -> bool {
        let state = self.state();
        let session = state.session.as_ref();
        session.is_some_and(|session| !session.is_over())
    }

    /// Uses it, unless it was let go.
    pub(crate) fn using(self: &Arc<Kept>) -> Option<Using> {
        let mut state = self.state();
        let session = state.session.clone()?;
        state.uses += 1;
        state.used += 1;
        Some(Using {
            session,
            kept: self.clone(),
            first: state.used == 1,
        })
    }

    /// Lets it go, so that it ends when nobody else has it.
    fn let_go(&self) {
        let session = self.state().session.take();
        if session.is_some() {
            self.life.keepers.fetch_sub(1, Ordering::SeqCst);
            self.life.let_go_by(&self.caller);
        }
    }

    /// Lets it go once nobody has used it for too long.
    fn unused(self: &Arc<Kept>, used: u64) {
        let Some(limit) = self.idle_limit else {
            return;
        };
        let limit = u64::try_from(limit.as_millis()).unwrap_or(u64::MAX);
        let Some(until) = UnixMillis::new(now().get().saturating_add(limit)) else {
            return;
        };
        let kept = Arc::downgrade(self);
        self.runtime.spawn(async move {
            wait_until(until).await;
            let Some(kept) = kept.upgrade() else {
                return;
            };
            let state = kept.state();
            let idle = state.uses == 0 && state.used == used;
            drop(state);
            if idle {
                kept.let_go();
            }
        });
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        self.let_go();
    }
}

/// The use of a session, as of one of its streams.
pub(crate) struct Using {
    /// A client that is made meanwhile shares it.
    pub(crate) session: Arc<Session>,
    kept: Arc<Kept>,
    /// It is the client's first of the session.
    pub(crate) first: bool,
}

impl fmt::Debug for Using {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.session.fmt(f)
    }
}

impl Drop for Using {
    fn drop(&mut self) {
        let mut state = self.kept.state();
        state.uses -= 1;
        let unused = (state.uses == 0).then_some(state.used);
        drop(state);
        if let Some(used) = unused {
            self.kept.unused(used);
        }
    }
}

/// A session that a client has had.
#[derive(Clone)]
pub(crate) struct Had {
    kept: Weak<Kept>,
    session: Weak<Session>,
    life: Arc<Life>,
}

/// A start of a session that is under way.
pub(crate) struct Starting(Arc<Inner>);

impl Drop for Starting {
    fn drop(&mut self) {
        self.0.starting.send_modify(|starting| *starting -= 1);
    }
}

impl Client {
    /// Ends each session that this client has and no other client of the person's, with
    /// what its streams hold: the agent is told, and the broker ends it. It returns once
    /// that is done, within 10 seconds, and nothing can be opened from then on.
    ///
    /// A session ends by itself when everything that uses it was dropped. A program that
    /// is about to exit calls this, since what it dropped takes a moment to end.
    pub async fn close(&self) {
        let inner = &self.0;
        inner.closed.send_replace(true);
        let ended = async {
            let mut starting = inner.starting.subscribe();
            let _ = starting.wait_for(|starting| *starting == 0).await;
            let had = inner.had().clone();
            let kept = had.iter().filter_map(|had| had.kept.upgrade());
            kept.for_each(|kept| kept.let_go());
            let others = |had: &Had| had.life.keepers.load(Ordering::SeqCst) > 0;
            let own: Vec<_> = had.into_iter().filter(|had| !others(had)).collect();
            let sessions = own.iter().filter_map(|had| had.session.upgrade());
            sessions.for_each(|session| session.close());
            for had in own {
                let _ = had.life.over.subscribe().wait_for(|over| *over).await;
            }
        };
        let _ = timeout(CLOSING, ended).await;
    }

    /// Returns once the client is closed.
    pub(crate) async fn closed(&self) {
        let mut closed = self.0.closed.subscribe();
        // Its other end is this client's, and stays.
        let _ = closed.wait_for(|closed| *closed).await;
    }

    pub(crate) fn is_closed(&self) -> bool {
        *self.0.closed.borrow()
    }

    /// Has a client that closes wait for a start.
    pub(crate) fn starting(&self) -> Starting {
        self.0.starting.send_modify(|starting| *starting += 1);
        Starting(self.0.clone())
    }

    /// Keeps a session.
    pub(crate) fn keep(&self, session: Arc<Session>) -> Arc<Kept> {
        let life = session.life().clone();
        life.keepers.fetch_add(1, Ordering::SeqCst);
        life.held_by(&self.0.caller);
        let kept = Arc::new(Kept {
            state: Mutex::new(State {
                session: Some(session.clone()),
                uses: 0,
                used: 0,
            }),
            life: life.clone(),
            caller: self.0.caller.clone(),
            idle_limit: *self.0.idle_limit(),
            runtime: Handle::current(),
        });
        kept.unused(0);
        let mut had = self.0.had();
        had.retain(|had| !*had.life.over.borrow());
        had.push(Had {
            kept: Arc::downgrade(&kept),
            session: Arc::downgrade(&session),
            life,
        });
        kept
    }
}
