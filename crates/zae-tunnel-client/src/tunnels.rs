//! A person's tunnels, as the broker knows them.

use std::{fmt, time::Duration};

use ::http::Method;
use serde::Deserialize;
use serde_json::json;
use tokio::time::{Instant, sleep_until};
use zae_tunnel_types::{
    Answer, AskedOf, Change, LocalTarget, Refused, Removal, ServiceName, ServiceRequest, Target,
    Tunnel, TunnelName,
};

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

/// What a tunnel's device did with a change that its owner asked of it from elsewhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The device made the change.
    Taken,
    /// The device refused it, for this reason, in words for a person.
    Refused { refusal: Refused, reason: String },
    /// The device has not answered yet, as when it is offline. It takes the change up when
    /// it is next online, and the tunnel's listing says then what it answered.
    Waiting,
}

/// How often a client asks whether the device has answered.
const ASKS_EVERY: Duration = Duration::from_secs(1);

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

    /// Asks the tunnel's broker to add a service to a tunnel of the person's, from
    /// elsewhere, and waits for as long as `patience` for the tunnel's device to answer. The
    /// device decides (ADR-0001-002, decision 10): it adds one only to a target that a person
    /// at it allowed, and of a name that the tunnel has not. A tunnel that the person does
    /// not have is [`Error::NoSuchService`], and one that no device has registered
    /// [`Error::TunnelOffline`].
    pub async fn add_service(
        &self,
        tunnel: &str,
        name: &str,
        target: &LocalTarget,
        patience: Duration,
    ) -> Result<Outcome, Error> {
        let Target { tunnel, service } = self::target(tunnel, name)?;
        let target = target.clone();
        let change = Change::Add {
            name: service,
            target,
        };
        self.ask(tunnel, change, patience).await
    }

    /// Asks the tunnel's broker to give a service that was added from elsewhere another
    /// target, and waits for the device's answer, as [`add_service`](Client::add_service)
    /// does. The device takes only a target that a person at it allowed, and changes no
    /// service that was set on it.
    pub async fn set_service(
        &self,
        tunnel: &str,
        name: &str,
        target: &LocalTarget,
        patience: Duration,
    ) -> Result<Outcome, Error> {
        let Target { tunnel, service } = self::target(tunnel, name)?;
        let target = target.clone();
        let change = Change::Set {
            name: service,
            target,
        };
        self.ask(tunnel, change, patience).await
    }

    /// Asks the tunnel's broker to remove a service that was added from elsewhere, and
    /// waits for the device's answer, as [`add_service`](Client::add_service) does. The
    /// device removes no service that was set on it.
    pub async fn remove_service(
        &self,
        tunnel: &str,
        name: &str,
        patience: Duration,
    ) -> Result<Outcome, Error> {
        let Target { tunnel, service } = self::target(tunnel, name)?;
        let change = Change::Remove { name: service };
        self.ask(tunnel, change, patience).await
    }

    /// Asks the broker for a change of a tunnel's services, and waits for as long as
    /// `patience` for its device to answer.
    async fn ask(
        &self,
        tunnel: TunnelName,
        change: Change,
        patience: Duration,
    ) -> Result<Outcome, Error> {
        let request = ServiceRequest {
            tunnel,
            change,
            plain_access: None,
        };
        let asked: AskedOf = self
            .0
            .caller
            .call(Method::POST, "/services", Some(json!(request)))
            .await?;
        let until = Instant::now() + patience;
        loop {
            // The broker has kept the change, and the device makes it whatever this hears
            // after: a listing that fails, and may pass, is no answer yet.
            let tunnels = match self.tunnels().await {
                Ok(tunnels) => tunnels,
                Err(Error::BrokerUnreachable(_)) => Vec::new(),
                Err(error) => return Err(error),
            };
            let tunnel = tunnels.iter().find(|it| it.name == asked.tunnel);
            let answer = tunnel
                .and_then(|tunnel| tunnel.asked.iter().find(|it| it.id == asked.asked.id))
                .and_then(|it| it.answer.clone());
            match answer {
                Some(Answer::Taken) => return Ok(Outcome::Taken),
                Some(Answer::Refused { refusal, reason }) => {
                    return Ok(Outcome::Refused { refusal, reason });
                }
                None if Instant::now() >= until => return Ok(Outcome::Waiting),
                None => sleep_until(until.min(Instant::now() + ASKS_EVERY)).await,
            }
        }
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
