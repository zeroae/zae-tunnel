//! A person's tunnels, as the broker knows them.

use std::{fmt, time::Duration};

use ::http::{HeaderValue, Method, Request, StatusCode, header};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use zae_tunnel_core::grant::Refusal as Refused;
use zae_tunnel_types::{MappingName, Target, Tunnel, TunnelName};

use crate::{AccessToken, Client, Error, error::words};

/// A registration code: what a person pastes on a box to register one tunnel. It is
/// a secret while it holds, and is not in what `Debug` prints.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct RegistrationCode {
    code: String,
    expires_in: u64,
}

impl RegistrationCode {
    /// The code itself.
    pub fn secret(&self) -> &str {
        &self.code
    }

    /// How long it held when the broker answered.
    pub fn expires_in(&self) -> Duration {
        Duration::from_secs(self.expires_in)
    }
}

impl fmt::Debug for RegistrationCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RegistrationCode(..)")
    }
}

#[derive(Deserialize)]
struct Listed {
    tunnels: Vec<Tunnel>,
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

impl Client {
    /// Gets a one-use registration code for a tunnel of this name, which is none that
    /// the person already uses. The code holds for minutes, and the name with it. A
    /// person gets so many within that time, and is then told how long to wait.
    pub async fn registration_code(&self, name: &str) -> Result<RegistrationCode, Error> {
        let name: TunnelName = name
            .parse()
            .map_err(|error| Error::InvalidName(format!("{name:?}: {error}")))?;
        let body = json!({"name": name});
        let code: RegistrationCode = self.call(Method::POST, "/tunnels", Some(body)).await?;
        // What a code is made of. It is printed, and nothing else may be as one.
        let part = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-');
        if code.code.is_empty() || !code.code.bytes().all(part) {
            return Err(Error::BrokerUnreachable(format!(
                "{} answered no registration code",
                self.0.broker.as_str()
            )));
        }
        Ok(code)
    }

    /// The person's tunnels, by name, each with its mappings as its box last reported
    /// them.
    pub async fn tunnels(&self) -> Result<Vec<Tunnel>, Error> {
        let Listed { tunnels } = self.call(Method::GET, "/tunnels", None).await?;
        Ok(tunnels)
    }

    /// Asks whether the person has a mapping, which starts no session.
    pub(crate) async fn check(&self, target: &Target) -> Result<(), Error> {
        let _: Target = self
            .call(Method::POST, "/check", Some(json!(target)))
            .await?;
        Ok(())
    }

    /// Calls the broker as the person.
    pub(crate) async fn call<A: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<A, Error> {
        let token = self.access_token().await?;
        self.call_with(&token, method, path, body).await
    }

    /// Calls the broker as the person of a token.
    pub(crate) async fn call_with<A: DeserializeOwned>(
        &self,
        token: &AccessToken,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<A, Error> {
        let mut bearer = HeaderValue::try_from(format!("Bearer {}", token.secret()))
            .map_err(|_| Error::SignInNeeded("what the app gave is no access token".into()))?;
        bearer.set_sensitive(true);
        let url = self.0.broker.join(path);
        let wrong = |why: String| Error::BrokerUnreachable(format!("{url}: {why}"));
        let mut request = Request::builder()
            .method(method)
            .uri(&url)
            .header(header::AUTHORIZATION, bearer);
        if body.is_some() {
            request = request.header(header::CONTENT_TYPE, "application/json");
        }
        let body = body.map(|body| body.to_string().into_bytes());
        let request = request.body(body.unwrap_or_default());
        let request = request.map_err(|error| wrong(error.to_string()))?;
        let answer = self.0.http.exchange(request).await?;
        if answer.status().is_success() {
            return serde_json::from_slice(answer.body())
                .map_err(|error| wrong(words(&error.to_string(), None)));
        }
        // API Gateway's own has no `error`.
        let refusal: Refusal = serde_json::from_slice(answer.body()).unwrap_or_default();
        let message = words(&refusal.message, None);
        Err(match (answer.status(), &*refusal.error) {
            // The token does not hold, or does not carry the broker's scope.
            (StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN, _) => Error::SignInNeeded(format!(
                "{} does not take the access token",
                self.0.broker.as_str()
            )),
            (_, "name_taken") => Error::NameTaken(message),
            (_, "invalid_name") => Error::InvalidName(message),
            (_, "cap_reached") if let Some(wait) = refusal.retry_after => Error::CapReached {
                reason: message,
                retry_after: Duration::from_secs(wait),
            },
            (_, "tunnel_offline") => Error::TunnelOffline(message),
            (_, "no_such_mapping") => Error::NoSuchMapping(message),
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

/// A mapping, by its tunnel's name and its own.
pub(crate) fn target(tunnel: &str, mapping: &str) -> Result<Target, Error> {
    let invalid = |name: &str, why: String| Error::InvalidName(format!("{name:?}: {why}"));
    Ok(Target {
        tunnel: tunnel
            .parse::<TunnelName>()
            .map_err(|error| invalid(tunnel, error.to_string()))?,
        mapping: mapping
            .parse::<MappingName>()
            .map_err(|error| invalid(mapping, error.to_string()))?,
    })
}
