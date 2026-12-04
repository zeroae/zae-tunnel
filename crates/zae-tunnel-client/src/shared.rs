//! The sessions that the clients which a person has in this process share.
//!
//! Whose a client is, its token says, and nobody here has verified that: a program may
//! act for people who bring it tokens of their own making. So it only says which session
//! to ask the broker about, and the broker, which verifies the token, says whether the
//! session is the client's. Nor is a client told what came of a start that is another's.

use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};

use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use serde::Deserialize;
use tokio::runtime;
use zae_tunnel_types::{Target, TunnelName};

use crate::{AccessToken, Client, Error, once::Once, session::Session};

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

impl Client {
    /// The session that another client of the person's has to a mapping's tunnel, once the
    /// broker has given this one a grant for it, or else one that this client starts.
    pub(crate) async fn join(&self, target: &Target) -> Result<Arc<Session>, Error> {
        let token = self.access_token().await?;
        let start = || {
            let (client, token, target) = (self.clone(), token.clone(), target.clone());
            async move { client.start(&token, &target).await.map(Arc::new) }
        };
        let Some(person) = person(&token) else {
            return start().await;
        };
        let key = Key {
            runtime: runtime::Handle::current().id(),
            broker: self.broker().to_owned(),
            person,
            tunnel: target.tunnel.clone(),
        };
        let goes_on = |session: &Weak<Session>| session.upgrade().is_some_and(|it| !it.is_over());
        loop {
            let own = Arc::new(Mutex::new(None));
            let starting = || {
                let (own, start) = (own.clone(), start());
                async move {
                    let started = start.await;
                    let there = started.as_ref().map(Arc::downgrade).map_err(|_| ());
                    *own.lock().unwrap_or_else(PoisonError::into_inner) = Some(started);
                    there
                }
            };
            let there = SESSIONS.get(key.clone(), goes_on, starting).await;
            if let Some(started) = own.lock().unwrap_or_else(PoisonError::into_inner).take() {
                return started;
            }
            let there = there.and_then(Result::ok);
            let Some(session) = there.and_then(|there| there.upgrade()) else {
                continue;
            };
            match session.ask(self, &token, target.mapping.clone()).await {
                Ok(()) => return Ok(session),
                // It ended meanwhile, or the broker does not know it as this client's.
                Err(Error::SessionLost(_)) if session.is_over() => {}
                Err(Error::SessionLost(_)) => return start().await,
                Err(error) => return Err(error),
            }
        }
    }
}

/// Whose a token says that it is.
fn person(token: &AccessToken) -> Option<String> {
    #[derive(Deserialize)]
    struct Claims {
        sub: String,
    }
    let mut parts = token.secret().split('.');
    let (Some(_), Some(claims), Some(_), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    let claims = BASE64_URL_SAFE_NO_PAD.decode(claims).ok()?;
    let Claims { sub } = serde_json::from_slice(&claims).ok()?;
    Some(sub).filter(|sub| !sub.is_empty())
}
