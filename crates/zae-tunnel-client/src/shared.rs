//! The sessions that the clients which a person has in this process share.
//!
//! Whose a client is, its token says, and nobody here has verified that: a program may
//! act for people who bring it tokens of their own making. So it only says which session
//! to ask the broker about, and the broker, which verifies the token, says whether the
//! session is the client's. Nor is a client told what came of a start that is another's.

use std::{
    collections::HashMap,
    pin::pin,
    sync::{
        Arc, LazyLock, Mutex, MutexGuard, PoisonError, Weak,
        atomic::{AtomicBool, Ordering},
    },
};

use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use serde::Deserialize;
use tokio::runtime;
use zae_tunnel_types::{Target, TunnelName};

use crate::{
    Client, Error,
    backoff::turn_of,
    caller::Credential,
    once::Once,
    session::{Session, closed, stopped},
};

/// What a session is shared by.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    /// The one that carries it. Another does not wait for what this one may never do.
    runtime: runtime::Id,
    broker: String,
    person: String,
    tunnel: TunnelName,
}

/// The sessions. Each lasts while a client has it, or one of its streams.
static SESSIONS: LazyLock<Once<Key, Weak<Session>, ()>> = LazyLock::new(Once::default);

/// Keeps a session that was started for those who wait for it.
type Waiting = Mutex<Option<Arc<Session>>>;

static WAITING: LazyLock<Mutex<HashMap<Key, Weak<Waiting>>>> = LazyLock::new(Mutex::default);

/// Where those wait who are there at the same time.
fn waiting(key: &Key) -> Arc<Waiting> {
    let mut all = locked(&WAITING);
    if let Some(waiting) = all.get(key).and_then(Weak::upgrade) {
        return waiting;
    }
    all.retain(|_, waiting| waiting.strong_count() > 0);
    let waiting = Arc::default();
    all.insert(key.clone(), Arc::downgrade(&waiting));
    waiting
}

impl Client {
    /// The session that another client of the person's has to a service's tunnel, once the
    /// broker has given this one a grant for it, or else one that this client starts.
    pub(crate) async fn join(&self, target: &Target) -> Result<Arc<Session>, Error> {
        let goes_on = |session: &Weak<Session>| session.upgrade().is_some_and(|it| it.is_shared());
        loop {
            let token = self.0.caller.credential().await?;
            let Some(person) = person_of(&token) else {
                let turn = self.turn(&target.tunnel);
                return self.start(token, target, &turn).await;
            };
            let key = Key {
                runtime: runtime::Handle::current().id(),
                broker: self.broker().to_owned(),
                person,
                tunnel: target.tunnel.clone(),
            };
            let waiting = waiting(&key);
            let own = Arc::new(Mutex::new(None));
            let starts = AtomicBool::new(false);
            let starting = || {
                starts.store(true, Ordering::Relaxed);
                let turn = turn_of((key.broker.clone(), key.person.clone(), key.tunnel.clone()));
                let (client, target) = (self.clone(), target.clone());
                let (own, waiting) = (own.clone(), waiting.clone());
                async move {
                    let started = client.start(token, &target, &turn).await;
                    *locked(&waiting) = started.as_ref().ok().cloned();
                    let there = started.as_ref().map(Arc::downgrade).map_err(|_| ());
                    *locked(&own) = Some(started);
                    there
                }
            };
            let mut getting = pin!(SESSIONS.get(key.clone(), goes_on, starting));
            let there = tokio::select! {
                there = &mut getting => there,
                () = self.closed() => match starts.load(Ordering::Relaxed) {
                    // It stops by itself.
                    true => getting.await,
                    false => return Err(closed()),
                },
            };
            if starts.load(Ordering::Relaxed) {
                return locked(&own).take().unwrap_or_else(|| Err(stopped()));
            }
            let there = there.and_then(Result::ok);
            let Some(session) = there.and_then(|there| there.upgrade()) else {
                continue;
            };
            // The one before may have run out while this client waited.
            let token = self.0.caller.credential().await?;
            if person_of(&token).as_ref() != Some(&key.person) {
                continue;
            }
            match session.ask(self, &token, target.service.clone()).await {
                Ok(()) => return Ok(session),
                // It ended meanwhile, or the broker does not know it as the person's, or
                // it takes no more grants.
                Err(Error::SessionLost(_)) => session.share_no_more(),
                // It may be to the tunnel that had the name before.
                Err(Error::NoSuchService(_)) => {
                    self.check(target).await?;
                    session.share_no_more();
                }
                Err(error) => return Err(error),
            }
        }
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whose a token says that it is.
pub(crate) fn person_of(token: &Credential) -> Option<String> {
    #[derive(Deserialize)]
    struct Claims {
        sub: String,
    }
    let mut parts = token.token()?.secret().split('.');
    let (Some(_), Some(claims), Some(_), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    let claims = BASE64_URL_SAFE_NO_PAD.decode(claims).ok()?;
    let Claims { sub } = serde_json::from_slice(&claims).ok()?;
    Some(sub).filter(|sub| !sub.is_empty())
}
