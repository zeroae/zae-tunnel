//! The broker's calls, as a person's.

use std::{pin::Pin, time::Duration};

use ::http::{HeaderValue, Method, Request, StatusCode, header};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use zae_tunnel_core::grant::Refusal as Refused;

use crate::{AccessToken, Error, broker::Broker, error::words, http::Http};

type TokenFuture = Pin<Box<dyn Future<Output = Result<AccessToken, Error>> + Send>>;

pub(crate) enum Authentication {
    Token(Box<dyn Fn() -> TokenFuture + Send + Sync>),
    #[cfg(feature = "iam")]
    Iam(Box<crate::iam::Iam>),
}

pub(crate) enum Credential {
    Token(AccessToken),
    #[cfg(feature = "iam")]
    Iam(aws_credential_types::Credentials),
}

impl Credential {
    pub(crate) fn token(&self) -> Option<&AccessToken> {
        match self {
            Self::Token(token) => Some(token),
            #[cfg(feature = "iam")]
            Self::Iam(_) => None,
        }
    }
}

/// What calls a broker as its owner.
pub(crate) struct Caller {
    pub(crate) broker: Broker,
    pub(crate) http: Http,
    authentication: Authentication,
}

/// What the broker answers a call it refuses.
#[derive(Default, Deserialize)]
struct Refusal {
    #[serde(default)]
    error: String,
    #[serde(default)]
    message: String,
    /// The seconds to wait, of a refusal that ends.
    #[serde(default)]
    retry_after: Option<u64>,
}

impl Caller {
    pub(crate) fn new<F, T>(broker: &str, access_token: F) -> Result<Caller, Error>
    where
        F: Fn() -> T + Send + Sync + 'static,
        T: Future<Output = Result<AccessToken, Error>> + Send + 'static,
    {
        Ok(Caller {
            broker: Broker::parse(broker)?,
            http: Http::new()?,
            authentication: Authentication::Token(Box::new(move || Box::pin(access_token()))),
        })
    }

    #[cfg(feature = "iam")]
    pub(crate) fn iam(broker: &str, metadata: Option<&Value>) -> Result<Self, Error> {
        let broker = Broker::parse(broker)?;
        let authentication =
            Authentication::Iam(Box::new(crate::iam::Iam::new(&broker, metadata)?));
        Ok(Self {
            broker,
            authentication,
            http: Http::new()?,
        })
    }

    pub(crate) async fn credential(&self) -> Result<Credential, Error> {
        match &self.authentication {
            Authentication::Token(token) => Ok(Credential::Token(token().await?)),
            #[cfg(feature = "iam")]
            Authentication::Iam(iam) => Ok(Credential::Iam(iam.credentials(&self.http).await?)),
        }
    }

    pub(crate) async fn access_token(&self) -> Result<AccessToken, Error> {
        match &self.authentication {
            Authentication::Token(token) => token().await,
            #[cfg(feature = "iam")]
            Authentication::Iam(_) => Err(Error::SignInNeeded(
                "an IAM client has no access token".into(),
            )),
        }
    }

    /// Calls the broker as the person.
    pub(crate) async fn call<A: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<A, Error> {
        let token = self.credential().await?;
        self.call_with(&token, method, path, body).await
    }

    /// Calls the broker as the person of a token.
    pub(crate) async fn call_with<A: DeserializeOwned>(
        &self,
        credential: &Credential,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<A, Error> {
        let url = self.broker.join(path);
        let wrong = |why: String| Error::BrokerUnreachable(format!("{url}: {why}"));
        let mut request = Request::builder().method(method).uri(&url);
        if body.is_some() {
            request = request.header(header::CONTENT_TYPE, "application/json");
        }
        let body = body.map(|body| body.to_string().into_bytes());
        let request = request.body(body.unwrap_or_default());
        let mut request = request.map_err(|error| wrong(error.to_string()))?;
        match credential {
            Credential::Token(token) => {
                let mut bearer = HeaderValue::try_from(format!("Bearer {}", token.secret()))
                    .map_err(|_| {
                        Error::SignInNeeded("what the app gave is no access token".into())
                    })?;
                bearer.set_sensitive(true);
                request.headers_mut().insert(header::AUTHORIZATION, bearer);
            }
            #[cfg(feature = "iam")]
            Credential::Iam(credentials) => {
                let Authentication::Iam(iam) = &self.authentication else {
                    return Err(Error::SignInNeeded("wrong credential for broker".into()));
                };
                iam.sign(&mut request, credentials, std::time::SystemTime::now())?;
            }
        }
        let answer = self.http.exchange(request).await?;
        if answer.status().is_success() {
            return serde_json::from_slice(answer.body())
                .map_err(|error| wrong(words(&error.to_string(), None)));
        }
        // API Gateway's own has no `error`.
        let refusal: Refusal = serde_json::from_slice(answer.body()).unwrap_or_default();
        let message = words(&refusal.message, None);
        Err(match (answer.status(), &*refusal.error) {
            #[cfg(feature = "iam")]
            (StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN, _)
                if matches!(credential, Credential::Iam(_)) =>
            {
                Error::SignInNeeded(format!(
                    "{} refused the IAM signature or invoke permission",
                    self.broker.as_str()
                ))
            }
            // The token does not hold, or does not carry the broker's scope.
            (StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN, _) => Error::SignInNeeded(format!(
                "{} does not take the access token",
                self.broker.as_str()
            )),
            (_, "name_taken") => Error::NameTaken(message),
            (_, "invalid_name") => Error::InvalidName(message),
            (_, "cap_reached") if let Some(wait) = refusal.retry_after => Error::CapReached {
                reason: message,
                retry_after: Duration::from_secs(wait),
            },
            (_, "busy") => Error::Busy(message),
            (_, "tunnel_offline") => Error::TunnelOffline(message),
            // One of the tunnel, as one of its services is.
            (_, "no_such_service" | "no_such_tunnel") => Error::NoSuchService(message),
            // It is gone, and its record with it.
            (_, "no_such_session") => Error::SessionLost(message),
            // The agent would say the same.
            (_, "protocol_unsupported") => Error::Refused(Refused::ProtocolUnsupported),
            (status, error) => {
                let why = if error.is_empty() {
                    message
                } else {
                    words(error, Some(&message))
                };
                wrong(format!("answered {} {why}", status.as_u16()))
            }
        })
    }
}
