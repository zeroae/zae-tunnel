//! The native client library: how a program reaches a tunnel.
//!
//! A [`Client`] takes the broker's URL and a function that returns a current access
//! token. The function is the app's own when the app already signs its users in to
//! the deployment's user pool. Otherwise it is `SignIn`'s, our own sign-in, which is
//! an optional part: the feature `sign-in`, on by default. With the optional `iam`
//! feature, `Client::iam` signs owner requests using the AWS default credential chain.
//!
//! A client [connects](Client::connect) to a service of a tunnel, which gives one stream
//! of bytes to the app on the device. It [listens](Client::listen) on a port of the machine
//! that leads to a service, for software that knows nothing of any tunnel, or on a port
//! for each of several services of one tunnel at once ([`Client::listen_all`]). It
//! [lists](Client::tunnels) its person's tunnels with their services, gets a
//! [registration code](Client::registration_code) for a new one,
//! [adds](Client::add_service), [changes](Client::set_service) and
//! [removes](Client::remove_service) a service of one from elsewhere, which its device
//! decides on, and [removes](Client::remove) one. The calls are made
//! within a Tokio runtime with its I/O and time enabled. Each of the broker's ends within
//! 30 seconds of getting the token.

mod backoff;
mod broker;
mod caller;
mod connect;
mod error;
mod http;
#[cfg(feature = "iam")]
mod iam;
mod kept;
mod listen;
mod once;
mod rate;
mod session;
mod shared;
#[cfg(feature = "sign-in")]
mod sign_in;
mod tunnels;

use std::{
    collections::HashMap,
    fmt,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use backoff::Turn;
use caller::Caller;
pub use connect::Stream;
pub use error::Error;
use kept::{Had, Kept};
pub use listen::{ListenOptions, Listener};
use once::Once;
use rate::RateCap;
#[cfg(feature = "sign-in")]
pub use sign_in::{
    BROWSER_PATIENCE, CONFIG_DIR, CONFIRMING, LoginMethod, SignIn, configuration_folder,
};
use tokio::sync::watch;
pub use tunnels::{Outcome, RegistrationCode};
pub use zae_tunnel_core::grant::Refusal;
use zae_tunnel_types::SessionId;
pub use zae_tunnel_types::{
    Added, Answer, Asked, Change, Host, LocalTarget, Refused, Service, ServiceName, Services,
    Tunnel, TunnelName,
};

/// An access token for the broker. It is a secret, and is not in what `Debug` prints.
#[derive(Clone, PartialEq, Eq)]
pub struct AccessToken(String);

impl AccessToken {
    pub fn new(token: impl Into<String>) -> AccessToken {
        AccessToken(token.into())
    }

    /// The token itself.
    pub fn secret(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for AccessToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AccessToken(..)")
    }
}

/// A person's client of one broker. Its authentication is chosen at construction.
///
/// It uses one session for each tunnel, which is paid for once, however many streams to
/// however many of the tunnel's services it has. It starts the session for the first of
/// them, and keeps it through a network that drops for a while or a machine that sleeps,
/// until it is dropped or [closed](Client::close), or for as long as an
/// [idle limit](Client::idle_limit) says. A clone is the same client. After a session
/// that could not start or was short-lived, the next waits, longer each time up to a
/// minute, as do those of the person's other clients for the same tunnel.
///
/// Clients that a program makes apart share their sessions too, if they are of one broker
/// and one person, and are used in one Tokio runtime. Who the person is, the access token
/// says: a user pool's does, and one that cannot be read is nobody's, so that its client
/// shares with its clones only. A client uses a session that another started once the
/// broker has told it that the session is its person's, and the session lasts until the
/// last of them is dropped, and the last of its streams.
///
/// A stream is open by a grant of the broker's, which lives for an hour or less. While it
/// is open, the client gets a fresh one in time, with a token as each call of it needs one,
/// also after the client itself was dropped. Once the grant ran out the stream moves
/// nothing until a fresh one comes, as one does when a client that slept past it wakes,
/// and where the broker gives none, the device closes it a minute after it hears the client.
/// A client that has no stream open makes no calls.
#[derive(Clone)]
pub struct Client(Arc<Inner>);

struct Inner {
    caller: Arc<Caller>,
    /// The session to each tunnel.
    /// Why there is none is told of the service it was wanted for.
    sessions: Once<TunnelName, Arc<Kept>, (ServiceName, Error)>,
    /// The further grants that it asked for. Another client asks for its own.
    grants: Once<(SessionId, ServiceName), (), Error>,
    /// Its turns where no token says whose they are.
    turns: Mutex<HashMap<TunnelName, Turn>>,
    idle_limit: Mutex<Option<Duration>>,
    had: Mutex<Vec<Had>>,
    /// How many starts are under way.
    starting: watch::Sender<usize>,
    closed: watch::Sender<bool>,
    rate_cap: Arc<RateCap>,
}

impl Inner {
    fn had(&self) -> MutexGuard<'_, Vec<Had>> {
        self.had.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn idle_limit(&self) -> MutexGuard<'_, Option<Duration>> {
        let limit = self.idle_limit.lock();
        limit.unwrap_or_else(PoisonError::into_inner)
    }
}

impl Client {
    /// A client of the broker at `broker`, an `https` URL with no path.
    ///
    /// `access_token` is called each time a token is needed, so it returns the one
    /// it holds while that is current. Its error is the error of the call that
    /// needed the token. Nothing is sent before a call needs it.
    pub fn new<F, T>(broker: &str, access_token: F) -> Result<Client, Error>
    where
        F: Fn() -> T + Send + Sync + 'static,
        T: Future<Output = Result<AccessToken, Error>> + Send + 'static,
    {
        Ok(Self::from_caller(Caller::new(broker, access_token)?))
    }

    /// A SigV4 client of an HTTPS IAM broker, using its deployment region and the AWS credential chain.
    #[cfg(feature = "iam")]
    pub fn iam(broker: &str) -> Result<Self, Error> {
        Ok(Self::from_caller(Caller::iam(broker, None)?))
    }

    /// The principal ARN API Gateway verified for this call to an IAM broker.
    #[cfg(feature = "iam")]
    pub async fn iam_principal(&self) -> Result<String, Error> {
        #[derive(serde::Deserialize)]
        struct Principal {
            arn: String,
        }
        let principal: Principal = self
            .0
            .caller
            .call(::http::Method::GET, "/whoami", None)
            .await?;
        Ok(principal.arn)
    }

    fn from_caller(caller: Caller) -> Self {
        Client(Arc::new(Inner {
            caller: Arc::new(caller),
            sessions: Once::default(),
            grants: Once::default(),
            turns: Mutex::default(),
            idle_limit: Mutex::default(),
            had: Mutex::default(),
            starting: watch::channel(0).0,
            closed: watch::channel(false).0,
            rate_cap: Arc::default(),
        }))
    }

    /// This client, which keeps a session for so long after the last stream that it had
    /// of it, and no longer. Without a limit, which is the default, it keeps a session
    /// until it is dropped or [closed](Client::close). It is for the sessions that the
    /// client has from now on.
    pub fn idle_limit(self, limit: Duration) -> Client {
        *self.0.idle_limit() = Some(limit);
        self
    }

    /// The broker's URL.
    pub fn broker(&self) -> &str {
        self.0.caller.broker.as_str()
    }

    fn turn(&self, tunnel: &TunnelName) -> Turn {
        let turns = self.0.turns.lock();
        let mut turns = turns.unwrap_or_else(PoisonError::into_inner);
        turns.entry(tunnel.clone()).or_default().clone()
    }

    /// The access token a call to the broker made now would carry.
    pub async fn access_token(&self) -> Result<AccessToken, Error> {
        self.0.caller.access_token().await
    }
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("broker", &self.broker())
            .finish_non_exhaustive()
    }
}
