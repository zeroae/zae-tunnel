//! The native client library: how a program reaches a tunnel.
//!
//! A [`Client`] takes the broker's URL and a function that returns a current access
//! token. The function is the app's own when the app already signs its users in to
//! the deployment's user pool. Otherwise it is `SignIn`'s, our own sign-in, which is
//! an optional part: the feature `sign-in`, on by default.
//!
//! A client [connects](Client::connect) to a mapping of a tunnel, which gives one stream
//! of bytes to the app on the box. It [listens](Client::listen) on a port of the machine
//! that leads to a mapping, for software that knows nothing of any tunnel. It
//! [lists](Client::tunnels) its person's tunnels with their mappings, and gets a
//! [registration code](Client::registration_code) for a new one. The calls are made
//! within a Tokio runtime with its I/O and time enabled. Each of the broker's ends within
//! 30 seconds of getting the token.

mod broker;
mod connect;
mod error;
mod http;
mod listen;
mod once;
mod rate;
mod session;
mod shared;
#[cfg(feature = "sign-in")]
mod sign_in;
mod tunnels;

use std::{fmt, pin::Pin, sync::Arc};

use broker::Broker;
pub use connect::Stream;
pub use error::Error;
use http::Http;
pub use listen::{ListenOptions, Listener};
use once::Once;
use rate::RateCap;
use session::Session;
#[cfg(feature = "sign-in")]
pub use sign_in::SignIn;
pub use tunnels::RegistrationCode;
pub use zae_tunnel_core::grant::Refusal;
use zae_tunnel_types::SessionId;
pub use zae_tunnel_types::{Host, LocalTarget, Mapping, MappingName, Mappings, Tunnel, TunnelName};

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

type TokenFuture = Pin<Box<dyn Future<Output = Result<AccessToken, Error>> + Send>>;

/// A person's client of one broker. It holds no AWS credentials.
///
/// It uses one session for each tunnel, which is paid for once, however many streams to
/// however many of the tunnel's mappings it has. It starts the session for the first of
/// them, and keeps it until it is dropped. A clone is the same client.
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
/// also after the client itself was dropped. Where the broker gives none, the box closes
/// the stream once the grant ran out. A client that has no stream open makes no calls.
#[derive(Clone)]
pub struct Client(Arc<Inner>);

struct Inner {
    broker: Arc<Broker>,
    http: Arc<Http>,
    access_token: Arc<dyn Fn() -> TokenFuture + Send + Sync>,
    /// The session to each tunnel.
    /// Why there is none is told of the mapping it was wanted for.
    sessions: Once<TunnelName, Arc<Session>, (MappingName, Error)>,
    /// The further grants that it asked for. Another client asks for its own.
    grants: Once<(SessionId, MappingName), (), Error>,
    rate_cap: Arc<RateCap>,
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
        Ok(Client(Arc::new(Inner {
            broker: Arc::new(Broker::parse(broker)?),
            http: Arc::new(Http::new()?),
            access_token: Arc::new(move || Box::pin(access_token())),
            sessions: Once::default(),
            grants: Once::default(),
            rate_cap: Arc::default(),
        })))
    }

    /// One that calls the same broker with the same token, and keeps none of its sessions.
    fn caller(&self) -> Client {
        Client(Arc::new(Inner {
            broker: self.0.broker.clone(),
            http: self.0.http.clone(),
            access_token: self.0.access_token.clone(),
            sessions: Once::default(),
            grants: Once::default(),
            rate_cap: self.0.rate_cap.clone(),
        }))
    }

    /// The broker's URL.
    pub fn broker(&self) -> &str {
        self.0.broker.as_str()
    }

    /// The access token a call to the broker made now would carry.
    pub async fn access_token(&self) -> Result<AccessToken, Error> {
        (self.0.access_token)().await
    }
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("broker", &self.broker())
            .finish_non_exhaustive()
    }
}
