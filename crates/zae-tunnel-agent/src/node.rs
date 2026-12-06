//! A managed node, as AWS's service knows this box for one tunnel.

use std::{
    mem,
    sync::{
        Mutex as Plain, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};
use tokio::sync::Mutex;
use zae_tunnel_core::tunnel::PROTOCOLS;
use zae_tunnel_native::{Broker, WebSocket};
use zae_tunnel_types::{Deregistration, Mappings, PublicKey, Reported, TunnelReport};

use crate::{
    AGENT_NAME, AGENT_VERSION, Error, Event, NodeKey, NotAKey, Registration, Tunnels,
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

/// What AWS calls its refusal of a key that is not the one it has for the node, as the
/// key the node had before AWS took another. Measured on 2026-12-05, in
/// `tests/recordings/key-not-taken.jsonl`, and written down in
/// `docs/research/2026-12-04-aws-session-behaviour.md`.
const KEY_NOT_TAKEN: &str = "InvalidSignatureException";

pub(crate) struct Node {
    service: Service,
    registration: Registration,
    /// Where its registration is kept, with its keys.
    tunnels: Tunnels,
    /// They are taken only by who holds `credentials`.
    keys: Mutex<Keys>,
    /// Whether it makes itself a new key once, when it first has credentials, as when
    /// AWS asks for one.
    new_key: AtomicBool,
    /// What became of its keys, which its tunnel tells.
    changes: Plain<Vec<Event>>,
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

/// The node's key, and one that AWS may have taken in its place.
struct Keys {
    current: NodeKey,
    next: Option<NodeKey>,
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
    pub(crate) fn new(
        service: Service,
        registration: Registration,
        tunnels: Tunnels,
    ) -> Result<Node, String> {
        let not_a_key = |error: NotAKey| error.to_string();
        let encryption_key = EncryptionKey::parse(&registration.encryption_key);
        let broker = Broker::parse(&registration.broker).map_err(|error| error.to_string())?;
        let next = registration.next_private_key.as_deref().map(NodeKey::parse);
        let keys = Keys {
            current: NodeKey::parse(&registration.private_key).map_err(not_a_key)?,
            next: next.transpose().map_err(not_a_key)?,
        };
        Ok(Node {
            service,
            tunnels,
            keys: Mutex::new(keys),
            new_key: AtomicBool::new(false),
            changes: Plain::default(),
            broker,
            public_key: encryption_key.map_err(not_a_key)?.public(),
            registration,
            credentials: Mutex::new(None),
            refused: Mutex::new(None),
            unknown: AtomicBool::new(false),
        })
    }

    /// Makes it a new key once, when it first has credentials, as when AWS asks for one.
    pub(crate) fn with_new_key(self) -> Node {
        self.new_key.store(true, Ordering::Relaxed);
        self
    }

    /// What became of its keys since this was last asked.
    pub(crate) fn changes(&self) -> Vec<Event> {
        let mut changes = self.changes.lock().unwrap_or_else(PoisonError::into_inner);
        mem::take(&mut *changes)
    }

    /// Whether AWS no longer knows the node, as it said the last time it was asked for
    /// credentials. Nothing the node signs is then taken, by AWS or by the tunnel's broker.
    pub(crate) fn unknown(&self) -> bool {
        self.unknown.load(Ordering::Relaxed)
    }

    pub(crate) fn instance_id(&self) -> &str {
        &self.registration.instance_id
    }

    /// Says that this box is there.
    pub(crate) async fn heartbeat(&self) -> Result<(), Error> {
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
        Ok(())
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
    /// there is time for a service that does not answer. When AWS asks with them for
    /// another key of the node's, the node makes one first.
    pub(crate) async fn credentials(&self) -> Result<Credentials, Error> {
        let mut kept = self.credentials.lock().await;
        if let Some(credentials) = &*kept
            && credentials.given.elapsed() < credentials.lifetime / 2
        {
            return Ok(credentials.clone());
        }
        let mut keys = self.keys.lock().await;
        let role = self.role(&mut keys).await;
        if let Ok(credentials) = &role
            && (credentials.rotate || self.new_key.swap(false, Ordering::Relaxed))
            && keys.next.is_none()
        {
            let change = match self.change_key(&mut keys).await {
                Ok(()) => Event::KeyChanged,
                Err(error) => Event::KeyNotChanged(error),
            };
            self.changes
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(change);
        }
        drop(keys);
        match (role, &*kept) {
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

    /// The role's credentials, asked for with the node's key. While the node has a key
    /// that AWS may have taken in place of it, it asks with that one first, and keeps the
    /// one that AWS takes.
    async fn role(&self, keys: &mut Keys) -> Result<Credentials, Error> {
        let mut next_refused = false;
        if let Some(next) = &keys.next {
            match self.role_with(next).await {
                Ok(credentials) => {
                    keys.current = keys.next.take().expect("it is there");
                    // Where this is not kept, the next run asks with both again.
                    let _ = self.keep(keys);
                    self.unknown.store(false, Ordering::Relaxed);
                    return Ok(credentials);
                }
                Err(Error::Refused { kind, .. }) => next_refused = kind == KEY_NOT_TAKEN,
                Err(_) => {}
            }
        }
        let answer = self.role_with(&keys.current).await;
        let unknown = matches!(&answer, Err(Error::Refused { kind, .. }) if kind == NODE_UNKNOWN);
        self.unknown.store(unknown, Ordering::Relaxed);
        // AWS refuses the one and takes the other, so it never took the one.
        if answer.is_ok() && next_refused {
            keys.next = None;
            let _ = self.keep(keys);
        }
        answer
    }

    async fn role_with(&self, key: &NodeKey) -> Result<Credentials, Error> {
        let identity = Identity::Node {
            instance_id: self.instance_id(),
            key,
        };
        let body = json!({"Fingerprint": self.registration.fingerprint});
        let operation = "RequestManagedInstanceRoleToken";
        let answer = self.call(operation, Some(identity), body).await?;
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

    /// Makes the node a new key, and has AWS take its public half, as AWS's agent does:
    /// the call is signed with the key that AWS has. The new key is kept before AWS is
    /// told of it, and the old one until AWS has taken the new one, so that a process
    /// that stops at any point leaves a key that AWS takes (`Registration`'s
    /// `next_private_key`). Where it is not known whether AWS took it, both are kept,
    /// and asking for credentials settles which.
    async fn change_key(&self, keys: &mut Keys) -> Result<(), Error> {
        let made = tokio::task::spawn_blocking(NodeKey::generate).await;
        let made = made.map_err(|error| Error::Unexpected(error.to_string()))?;
        let public = made.public();
        keys.next = Some(made);
        if let Err(error) = self.keep(keys) {
            keys.next = None;
            return Err(Error::Unexpected(format!(
                "the new key could not be kept: {error}"
            )));
        }
        let identity = Identity::Node {
            instance_id: self.instance_id(),
            key: &keys.current,
        };
        let body = json!({"NewPublicKey": public, "NewPublicKeyType": "Rsa"});
        let answer = self
            .call("UpdateManagedInstancePublicKey", Some(identity), body)
            .await;
        match answer {
            Ok(_) => {
                keys.current = keys.next.take().expect("it is there");
                // Where this is not kept, the next run asks with both keys, and AWS takes
                // the new one.
                let _ = self.keep(keys);
                Ok(())
            }
            // AWS did not take it.
            Err(error @ Error::Refused { .. }) => {
                keys.next = None;
                let _ = self.keep(keys);
                Err(error)
            }
            Err(error) => Err(error),
        }
    }

    /// Writes the node's keys into its registration.
    fn keep(&self, keys: &Keys) -> std::io::Result<()> {
        let registration = Registration {
            private_key: keys.current.private(),
            next_private_key: keys.next.as_ref().map(NodeKey::private),
            ..self.registration.clone()
        };
        self.tunnels.rewrite(&registration)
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
