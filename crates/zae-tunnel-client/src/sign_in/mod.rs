//! Our own sign-in.

use std::{
    fmt, io,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, SystemTime},
};

use futures_util::{
    FutureExt,
    future::{BoxFuture, Shared},
};

mod callback;
mod http;
mod server;
mod store;

use crate::{AccessToken, Error, broker::Broker};
use callback::Callback;
use http::Http;
use server::{Server, Tokens};
use store::Store;

/// How long before it expires an access token is renewed.
const EARLY: Duration = Duration::from_secs(60);

/// A person's sign-in to a broker: OAuth's authorization code grant with PKCE
/// (RFC 7636) and a loopback redirect (RFC 8252).
///
/// Its [`access_token`](SignIn::access_token) is the function that a
/// [`Client`](crate::Client) takes:
///
/// ```no_run
/// # async fn example() -> Result<(), zae_tunnel_client::Error> {
/// use zae_tunnel_client::{Client, SignIn};
///
/// let broker = "https://broker.example";
/// let sign_in = SignIn::new(broker, "/home/me/.config/my-app/sign-in")?;
/// sign_in.sign_in(|address| println!("Open {address}")).await?;
///
/// let client = Client::new(broker, move || {
///     let sign_in = sign_in.clone();
///     async move { sign_in.access_token().await }
/// })?;
/// # Ok(())
/// # }
/// ```
///
/// # What is kept
///
/// Only the refresh token is, with where it came from, in one file for each broker.
/// On Unix the file and its folder are their user's alone from their creation; on
/// Windows they have the permissions of the folder they are in, so give one in the
/// local profile folder. A renewal sends the refresh token only where the sign-in
/// got it, whatever the broker's metadata document says since.
///
/// # What is checked
///
/// A sign-in holds only when the user pool's keys verify its access token, and the
/// token is for our client and carries our scope. The broker checks the same on each
/// call; here it makes a deployment that does not fit together fail at the sign-in
/// and say why. A renewed token comes from the same place and is not checked again.
///
/// A clone is the same sign-in. Calls are made within a Tokio runtime with its I/O
/// and time enabled.
#[derive(Clone)]
pub struct SignIn(Arc<Inner>);

struct Inner {
    broker: Broker,
    http: Http,
    store: Store,
    /// Locked through a change of what is kept, so that what is held goes with it.
    held: Mutex<Held>,
}

/// The access token as this process holds it.
enum Held {
    None,
    Token(Token),
    /// A renewal, which every caller waits for.
    Renewal(Renewal),
}

struct Token {
    access: AccessToken,
    renew: SystemTime,
}

type Renewal = Shared<BoxFuture<'static, Result<AccessToken, Error>>>;

impl SignIn {
    /// A sign-in to the broker at `broker`, kept in `folder`, which is for sign-ins
    /// alone.
    pub fn new(broker: &str, folder: impl Into<PathBuf>) -> Result<SignIn, Error> {
        let broker = Broker::parse(broker)?;
        Ok(SignIn(Arc::new(Inner {
            http: Http::new()?,
            store: Store::new(folder.into(), &broker),
            held: Mutex::new(Held::None),
            broker,
        })))
    }

    /// Signs a person in. `open` is called once, with the address to open in their
    /// browser, and must not wait for them: the browser comes back to this process,
    /// and then the call returns.
    ///
    /// Until the browser comes back the call waits. Dropped, it listens no more.
    pub async fn sign_in(&self, open: impl FnOnce(&str)) -> Result<(), Error> {
        let inner = &*self.0;
        let server = Server::read(&inner.http, &inner.broker).await?;
        let callback = Callback::listen()
            .await
            .map_err(|error| Error::SignInNeeded(format!("no port to come back to: {error}")))?;
        let redirect = callback.redirect().clone();
        let (address, state, verifier) = server.authorize(&redirect);
        open(address.as_str());
        let code = callback.answer(state.secret()).await?;
        let tokens = server
            .exchange(&inner.http, code, &redirect, verifier)
            .await?;
        let Some(refresh_token) = tokens.refresh.clone() else {
            return Err(Error::SignInNeeded("there is no refresh token".into()));
        };
        server.check(&inner.http, &tokens.access).await?;
        let mut held = inner.held();
        inner.store.write(&server.kept(refresh_token))?;
        *held = Held::Token(tokens.into());
        Ok(())
    }

    /// A current access token: the one held, or a renewed one when that is about to
    /// expire. Callers at the same time share one renewal. Nobody is asked anything.
    pub async fn access_token(&self) -> Result<AccessToken, Error> {
        let renewal = {
            let mut held = self.0.held();
            match &*held {
                Held::Token(token) if SystemTime::now() < token.renew => {
                    return Ok(token.access.clone());
                }
                Held::Renewal(renewal) if renewal.peek().is_none() => renewal.clone(),
                _ => {
                    let renewal = self.renewal();
                    *held = Held::Renewal(renewal.clone());
                    renewal
                }
            }
        };
        renewal.await
    }

    /// Signs out on this machine: removes the file and forgets the access token.
    pub fn sign_out(&self) -> io::Result<()> {
        let mut held = self.0.held();
        *held = Held::None;
        self.0.store.remove()
    }
}

impl SignIn {
    /// Starts a renewal. It goes on when its callers give up, because the refresh
    /// token it uses may hold only once.
    fn renewal(&self) -> Renewal {
        let inner = Arc::clone(&self.0);
        let task = tokio::spawn(async move {
            let renewed = inner.renew().await;
            let mut held = inner.held();
            if renewed.is_err() && matches!(*held, Held::Renewal(_)) {
                *held = Held::None;
            }
            renewed
        });
        let stopped = || Err(Error::BrokerUnreachable("the renewal was stopped".into()));
        async move { task.await.unwrap_or_else(|_| stopped()) }
            .boxed()
            .shared()
    }
}

impl Inner {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Gets a new access token for the refresh token that is kept, and holds it.
    async fn renew(&self) -> Result<AccessToken, Error> {
        loop {
            let Some(kept) = self.store.read()? else {
                let broker = self.broker.as_str();
                return Err(Error::SignInNeeded(format!("not signed in to {broker}")));
            };
            let server = Server::read(&self.http, &self.broker).await?;
            if server.kept(kept.refresh_token.clone()) != kept {
                return Err(Error::SignInNeeded(
                    "the broker's sign-in is another one now".into(),
                ));
            }
            let renewed = server.refresh(&self.http, kept.refresh_token.clone()).await;
            match renewed {
                Ok(tokens) => {
                    let token = tokens.refresh.clone();
                    let new = server.kept(token.unwrap_or_else(|| kept.refresh_token.clone()));
                    let mut held = self.held();
                    if self.store.replace(&kept, &new)? {
                        let access = tokens.access.clone();
                        *held = Held::Token(tokens.into());
                        return Ok(access);
                    }
                }
                Err(Error::SignInNeeded(reason)) => {
                    if self.store.read()?.as_ref() == Some(&kept) {
                        return Err(Error::SignInNeeded(reason));
                    }
                }
                Err(error) => return Err(error),
            }
            // What is kept is not what this renewal began with: another process
            // renewed it, signed in or signed out.
        }
    }
}

impl From<Tokens> for Token {
    fn from(tokens: Tokens) -> Token {
        Token {
            access: tokens.access,
            renew: tokens.expires - EARLY,
        }
    }
}

impl fmt::Debug for SignIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignIn")
            .field("broker", &self.0.broker.as_str())
            .finish_non_exhaustive()
    }
}

/// The words of an OAuth error, for a person to read. What RFC 6749 does not allow
/// in them is left out.
fn words(error: &str, description: Option<&str>) -> String {
    let allowed = |text: &str| -> String {
        let allowed = |c: &char| matches!(c, ' '..='~') && !matches!(c, '"' | '\\');
        text.chars().filter(allowed).take(200).collect()
    };
    match description {
        Some(description) => format!("{}: {}", allowed(error), allowed(description)),
        None => allowed(error),
    }
}
