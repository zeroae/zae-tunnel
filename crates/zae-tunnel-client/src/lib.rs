//! The native client library: how a program reaches a tunnel.
//!
//! A [`Client`] takes the broker's URL and a function that returns a current access
//! token. The function is the app's own when the app already signs its users in to
//! the deployment's user pool. Otherwise it is `SignIn`'s, our own sign-in, which is
//! an optional part: the feature `sign-in`, on by default.
//!
//! A client [connects](Client::connect) to a mapping of a tunnel, which gives one stream
//! of bytes to the app on the box. It [lists](Client::tunnels) its person's tunnels with
//! their mappings, and gets a [registration code](Client::registration_code) for a new
//! one. The calls are made within a Tokio runtime with its I/O and time enabled. Each of
//! the broker's ends within 30 seconds of getting the token.

mod broker;
mod connect;
mod error;
mod http;
#[cfg(feature = "sign-in")]
mod sign_in;
mod tunnels;

use std::{fmt, pin::Pin};

use broker::Broker;
pub use connect::Stream;
pub use error::Error;
use http::Http;
#[cfg(feature = "sign-in")]
pub use sign_in::SignIn;
pub use tunnels::RegistrationCode;
pub use zae_tunnel_core::grant::Refusal;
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
pub struct Client {
    broker: Broker,
    http: Http,
    access_token: Box<dyn Fn() -> TokenFuture + Send + Sync>,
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
        Ok(Client {
            broker: Broker::parse(broker)?,
            http: Http::new()?,
            access_token: Box::new(move || Box::pin(access_token())),
        })
    }

    /// The broker's URL.
    pub fn broker(&self) -> &str {
        self.broker.as_str()
    }

    /// The access token a call to the broker made now would carry.
    pub async fn access_token(&self) -> Result<AccessToken, Error> {
        (self.access_token)().await
    }
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("broker", &self.broker())
            .finish_non_exhaustive()
    }
}
