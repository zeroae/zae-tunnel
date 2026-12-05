//! A managed node, as AWS's service knows this box for one tunnel.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};
use tokio::sync::Mutex;
use zae_tunnel_core::tunnel::PROTOCOLS;
use zae_tunnel_native::{Broker, WebSocket};
use zae_tunnel_types::{Deregistration, Mappings, PublicKey, Reported, TunnelReport};

use crate::{
    AGENT_NAME, AGENT_VERSION, Error, NodeKey, NotAKey, Registration,
    clock::Moment,
    key::EncryptionKey,
    service::{Call, Channel, Service},
    sign::Identity,
};

/// What AWS calls its refusal of a node's own key, which it answers once it no longer
/// knows the node: it was deregistered, as when its owner removed its tunnel through its
/// broker. Measured on 2026-12-04, in `tests/recordings/node-removed.jsonl`, and written
/// down in `docs/research/2026-12-04-aws-session-behaviour.md`.
const NODE_UNKNOWN: &str = "AccessDeniedException";

pub(crate) struct Node {
    service: Service,
    registration: Registration,
    key: NodeKey,
    broker: Broker,
    /// The public half of the tunnel's encryption key.
    public_key: PublicKey,
    credentials: Mutex<Option<Credentials>>,
    /// Those that AWS refused last. They are for asking the tunnel's broker whether it
    /// has the tunnel still, which a node that AWS no longer knows has no others for.
    refused: Mutex<Option<Credentials>>,
    /// Whether AWS refused the node's own key the last time it was asked for credentials.
    unknown: AtomicBool,
}

/// The node's role's, which AWS gives for an hour.
#[derive(Clone)]
pub(crate) struct Credentials {
    access_key_id: String,
    secret_access_key: String,
    session_token: String,
    given: Moment,
    lifetime: Duration,
    /// Whether AWS asks with them for another key of the node's.
    rotate: bool,
}

impl Node {
    /// `Err` says what of the registration is none.
    pub(crate) fn new(service: Service, registration: Registration) -> Result<Node, String> {
        let not_a_key = |error: NotAKey| error.to_string();
        let encryption_key = EncryptionKey::parse(&registration.encryption_key);
        let broker = Broker::parse(&registration.broker).map_err(|error| error.to_string())?;
        Ok(Node {
            service,
            key: NodeKey::parse(&registration.private_key).map_err(not_a_key)?,
            broker,
            public_key: encryption_key.map_err(not_a_key)?.public(),
            registration,
            credentials: Mutex::new(None),
            refused: Mutex::new(None),
            unknown: AtomicBool::new(false),
        })
    }

    /// Whether AWS no longer knows the node, as it said the last time it was asked for
    /// credentials. Nothing the node signs is then taken, by AWS or by the tunnel's broker.
    pub(crate) fn unknown(&self) -> bool {
        self.unknown.load(Ordering::Relaxed)
    }

    pub(crate) fn instance_id(&self) -> &str {
        &self.registration.instance_id
    }

    /// Says that this box is there, and whether AWS asks for another key of it.
    pub(crate) async fn heartbeat(&self) -> Result<bool, Error> {
        let body = json!({
            "InstanceId": self.instance_id(),
            "AgentName": AGENT_NAME,
            "AgentVersion": AGENT_VERSION,
            "AgentStatus": "Active",
            "PlatformType": platform(),
            "ComputerName": gethostname::gethostname().to_string_lossy(),
            "SSMConnectionChannel": "ssmmessages",
        });
        let credentials = self.credentials().await?;
        let identity = Some(credentials.identity());
        let answer = self.call("UpdateInstanceInformation", identity, body).await;
        self.checked(&credentials, answer).await?;
        Ok(credentials.rotate)
    }

    /// Opens a channel's WebSocket.
    pub(crate) async fn open(&self, channel: &Channel<'_>) -> Result<WebSocket, Error> {
        let credentials = self.credentials().await?;
        let region = &self.registration.region;
        let identity = credentials.identity();
        let opened = self.service.open(region, &identity, channel).await;
        self.checked(&credentials, opened).await
    }

    /// Asks for the token that a channel's first frame carries.
    pub(crate) async fn token(&self, channel: &Channel<'_>) -> Result<String, Error> {
        let credentials = self.credentials().await?;
        let region = &self.registration.region;
        let identity = credentials.identity();
        let token = self.service.token(region, &identity, channel).await;
        self.checked(&credentials, token).await
    }

    /// Reports to the tunnel's broker. Whatever it answers, it is not AWS's word on the
    /// credentials, which are used on.
    pub(crate) async fn report(
        &self,
        credentials: &Credentials,
        mappings: Mappings,
        sent: u64,
    ) -> Result<Reported, Error> {
        let report = TunnelReport {
            tunnel: self.registration.tunnel.clone(),
            public_key: self.public_key,
            protocols: PROTOCOLS.to_vec(),
            mappings,
            sent,
        };
        let region = &self.registration.region;
        let identity = credentials.identity();
        let reported = self
            .service
            .report(&self.broker, region, &identity, &report);
        reported.await
    }

    /// Asks the tunnel's broker to remove it.
    pub(crate) async fn deregister(&self) -> Result<(), Error> {
        let credentials = self.credentials().await?;
        let removal = Deregistration {
            tunnel: self.registration.tunnel.clone(),
        };
        let region = &self.registration.region;
        let identity = credentials.identity();
        let removed = self
            .service
            .deregister(&self.broker, region, &identity, &removal);
        removed.await
    }

    async fn call(
        &self,
        operation: &str,
        identity: Option<Identity<'_>>,
        body: Value,
    ) -> Result<Value, Error> {
        let region = &self.registration.region;
        let call = Call {
            region,
            operation,
            identity,
            body,
        };
        self.service.call(call).await
    }

    /// The role's credentials. Others are asked for at half of their time, so that
    /// there is time for a service that does not answer.
    pub(crate) async fn credentials(&self) -> Result<Credentials, Error> {
        let mut kept = self.credentials.lock().await;
        if let Some(credentials) = &*kept
            && credentials.given.elapsed() < credentials.lifetime / 2
        {
            return Ok(credentials.clone());
        }
        match (self.role().await, &*kept) {
            (Ok(credentials), _) => Ok(kept.insert(credentials).clone()),
            (Err(_), Some(old)) if old.given.elapsed() < old.lifetime => Ok(old.clone()),
            (Err(error), _) => Err(error),
        }
    }

    /// The role's credentials, or else those that AWS refused last, while their time
    /// lasts.
    pub(crate) async fn credentials_for_broker(&self) -> Result<Credentials, Error> {
        let error = match self.credentials().await {
            Ok(credentials) => return Ok(credentials),
            Err(error) => error,
        };
        match &*self.refused.lock().await {
            Some(refused) if refused.given.elapsed() < refused.lifetime => Ok(refused.clone()),
            _ => Err(error),
        }
    }

    async fn role(&self) -> Result<Credentials, Error> {
        let identity = Identity::Node {
            instance_id: self.instance_id(),
            key: &self.key,
        };
        let body = json!({"Fingerprint": self.registration.fingerprint});
        let operation = "RequestManagedInstanceRoleToken";
        let answer = self.call(operation, Some(identity), body).await;
        let unknown = matches!(&answer, Err(Error::Refused { kind, .. }) if kind == NODE_UNKNOWN);
        self.unknown.store(unknown, Ordering::Relaxed);
        let answer = answer?;
        let text = |name: &str| {
            let text = answer[name].as_str().map(str::to_owned);
            text.ok_or_else(|| Error::Unexpected(format!("{operation} gives no {name}")))
        };
        Ok(Credentials {
            access_key_id: text("AccessKeyId")?,
            secret_access_key: text("SecretAccessKey")?,
            session_token: text("SessionToken")?,
            given: Moment::now(),
            lifetime: until(&answer["TokenExpirationDate"]),
            rotate: answer["UpdateKeyPair"].as_bool() == Some(true),
        })
    }

    /// The answer to a call with these credentials, which are not used again when it is
    /// a refusal: they may be what is refused.
    async fn checked<T>(
        &self,
        credentials: &Credentials,
        answer: Result<T, Error>,
    ) -> Result<T, Error> {
        if matches!(answer, Err(Error::Refused { .. })) {
            let mut kept = self.credentials.lock().await;
            if let Some(refused) = kept.take_if(|it| it.session_token == credentials.session_token)
            {
                *self.refused.lock().await = Some(refused);
            }
        }
        answer
    }
}

impl Credentials {
    fn identity(&self) -> Identity<'_> {
        Identity::Role {
            access_key_id: &self.access_key_id,
            secret_access_key: &self.secret_access_key,
            session_token: Some(&self.session_token),
        }
    }
}

/// The time until a number of seconds since 1970.
fn until(seconds: &Value) -> Duration {
    let seconds = seconds.as_f64().unwrap_or_default();
    let then = Duration::try_from_secs_f64(seconds).unwrap_or_default();
    let then = UNIX_EPOCH.checked_add(then).unwrap_or(UNIX_EPOCH);
    then.duration_since(SystemTime::now()).unwrap_or_default()
}

/// This system, as AWS names it.
pub(crate) fn platform() -> &'static str {
    match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "MacOS",
        _ => "Linux",
    }
}
