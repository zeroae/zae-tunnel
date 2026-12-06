//! A person's tunnels, as the broker knows them.

use std::{fmt, time::Duration};

use ::http::Method;
use serde::Deserialize;
use serde_json::json;
use zae_tunnel_types::{Removal, ServiceName, Target, Tunnel, TunnelName};

use crate::{Client, Error};

/// A registration code: what a person pastes on a device to register one tunnel. It is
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

impl Client {
    /// Gets a one-use registration code for a tunnel of this name, which is none that
    /// the person already uses. The code holds for minutes, and the name with it. A
    /// person gets so many within that time, and is then told how long to wait.
    pub async fn registration_code(&self, name: &str) -> Result<RegistrationCode, Error> {
        let name: TunnelName = name
            .parse()
            .map_err(|error| Error::InvalidName(format!("{name:?}: {error}")))?;
        let body = json!({"name": name});
        let code: RegistrationCode = self
            .0
            .caller
            .call(Method::POST, "/tunnels", Some(body))
            .await?;
        // What a code is made of. It is printed, and nothing else may be as one.
        let part = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-');
        if code.code.is_empty() || !code.code.bytes().all(part) {
            return Err(Error::BrokerUnreachable(format!(
                "{} answered no registration code",
                self.broker()
            )));
        }
        Ok(code)
    }

    /// The person's tunnels, by name, each with its services as its device last reported
    /// them.
    pub async fn tunnels(&self) -> Result<Vec<Tunnel>, Error> {
        let Listed { tunnels } = self.0.caller.call(Method::GET, "/tunnels", None).await?;
        Ok(tunnels)
    }

    /// Removes a tunnel of the person's, by its name. Its sessions end, whoever has them,
    /// its device can register it no more, and its name is free. A tunnel that the person
    /// does not have is [`Error::NoSuchService`].
    pub async fn remove(&self, name: &str) -> Result<(), Error> {
        let tunnel: TunnelName = name
            .parse()
            .map_err(|error| Error::InvalidName(format!("{name:?}: {error}")))?;
        let body = json!(Removal { tunnel });
        let _: Removal = self
            .0
            .caller
            .call(Method::POST, "/remove", Some(body))
            .await?;
        Ok(())
    }

    /// Asks whether the person has a service, which starts no session.
    pub(crate) async fn check(&self, target: &Target) -> Result<(), Error> {
        let _: Target = self
            .0
            .caller
            .call(Method::POST, "/check", Some(json!(target)))
            .await?;
        Ok(())
    }
}

/// A service, by its tunnel's name and its own.
pub(crate) fn target(tunnel: &str, service: &str) -> Result<Target, Error> {
    let invalid = |name: &str, why: String| Error::InvalidName(format!("{name:?}: {why}"));
    Ok(Target {
        tunnel: tunnel
            .parse::<TunnelName>()
            .map_err(|error| invalid(tunnel, error.to_string()))?,
        service: service
            .parse::<ServiceName>()
            .map_err(|error| invalid(service, error.to_string()))?,
    })
}
