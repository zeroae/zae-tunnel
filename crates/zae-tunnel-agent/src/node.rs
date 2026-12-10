//! A managed node, as AWS's service knows this machine for one tunnel.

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
use zae_tunnel_core::grant::Protocol;
use zae_tunnel_native::{Broker, WebSocket};
use zae_tunnel_types::{Answered, Deregistration, PublicKey, Reported, Services, TunnelReport};

use crate::{
    AGENT_NAME, AGENT_VERSION, Error, Event, NodeKey, NotAKey, Registration, Tunnels,
    clock::Moment,
    key::EncryptionKey,
    remote::{Call, Channel, Remote},
    sign::Identity,
};

/// What AWS calls its refusal of a node's own key, and the words it says it in, which it
/// answers once it no longer knows the node: it was deregistered, as when its owner removed
/// its tunnel through its broker. The words count too, so that only the answer that was
/// measured means that. Recorded in `tests/recordings/node-removed.jsonl`, and written down in
/// `docs/research/2026-12-04-aws-session-behaviour.md`, fact 5.
const NODE_UNKNOWN: (&str, &str) = ("AccessDeniedException", "Authentication failed");

pub(crate) struct Node {
    remote: Remote,
    registration: Registration,
    /// Where its registration is kept, with its keys.
    tunnels: Tunnels,
    /// They are taken only by who holds `credentials`.
    keys: Mutex<Keys>,
    /// Whether it makes itself a new key once, as when AWS asks for one.
    new_key: AtomicBool,
    /// Whether AWS asked for a new key of it, with the credentials it gave last.
    asked: AtomicBool,
    /// Whether AWS took the key it has and not the one it keeps beside it, the last time
    /// it was asked with both, so that it is told of that one again.
    not_taken: AtomicBool,
    /// What became of a key that AWS may have taken, once that is settled, which its
    /// tunnel tells.
    settled: Plain<Vec<Event>>,
    broker: Broker,
    /// The public half of the tunnel's encryption key.
    public_key: PublicKey,
    credentials: Mutex<Option<Credentials>>,
    /// Those that AWS refused last. They are for asking the tunnel's broker whether it
    /// has the tunnel still, which a node that AWS no longer knows has no others for.
    refused: Mutex<Option<Credentials>>,
    /// Whether AWS refused the node's own key the last time it was asked for credentials.
    unknown: AtomicBool,
    /// When AWS began to refuse it so at every request for credentials, if it has not
    /// answered any otherwise since.
    unknown_since: Plain<Option<Moment>>,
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
        remote: Remote,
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
            remote,
            tunnels,
            keys: Mutex::new(keys),
            new_key: AtomicBool::new(false),
            asked: AtomicBool::new(false),
            not_taken: AtomicBool::new(false),
            settled: Plain::default(),
            broker,
            public_key: encryption_key.map_err(not_a_key)?.public(),
            registration,
            credentials: Mutex::new(None),
            refused: Mutex::new(None),
            unknown: AtomicBool::new(false),
            unknown_since: Plain::default(),
        })
    }

    /// Makes it a new key once, as when AWS asks for one.
    pub(crate) fn with_new_key(self) -> Node {
        self.new_key.store(true, Ordering::Relaxed);
        self
    }

    /// What became of the keys that AWS may have taken, since this was last asked.
    pub(crate) fn settled(&self) -> Vec<Event> {
        let mut settled = self.settled.lock().unwrap_or_else(PoisonError::into_inner);
        mem::take(&mut *settled)
    }

    /// Whether AWS no longer knows the node, as it said the last time it was asked for
    /// credentials. Nothing the node signs is then taken, by AWS or by the tunnel's broker.
    pub(crate) fn unknown(&self) -> bool {
        self.unknown.load(Ordering::Relaxed)
    }

    /// For how long AWS has refused the node's own key at every request for credentials,
    /// as it refuses a deregistered node's. `None` where its last answer was another.
    pub(crate) fn unknown_for(&self) -> Option<Duration> {
        let since = self.unknown_since.lock();
        let since = since.unwrap_or_else(PoisonError::into_inner);
        since.map(|since| since.elapsed())
    }

    pub(crate) fn instance_id(&self) -> &str {
        &self.registration.instance_id
    }

    /// Says that this machine is there.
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
        let opened = self.remote.open(region, &identity, channel).await;
        self.checked(&credentials, opened).await
    }

    /// Asks for the token that a channel's first frame carries.
    pub(crate) async fn token(&self, channel: &Channel<'_>) -> Result<String, Error> {
        let credentials = self.credentials().await?;
        let region = &self.registration.region;
        let identity = credentials.identity();
        let token = self.remote.token(region, &identity, channel).await;
        self.checked(&credentials, token).await
    }

    /// Reports to the tunnel's broker, with the encryption protocols that the tunnel
    /// accepts. Whatever it answers, it is not AWS's word on the credentials, which are
    /// used on.
    pub(crate) async fn report(
        &self,
        credentials: &Credentials,
        (services, protocols): (Services, Vec<Protocol>),
        sent: u64,
        answered: Vec<Answered>,
    ) -> Result<Reported, Error> {
        let report = TunnelReport {
            tunnel: self.registration.tunnel.clone(),
            public_key: self.public_key,
            protocols,
            services,
            sent,
            answered,
        };
        let region = &self.registration.region;
        let identity = credentials.identity();
        let reported = self.remote.report(&self.broker, region, &identity, &report);
        reported.await
    }

    /// Keeps, of the addresses that the tunnel's broker answered a report with, those
    /// whose own metadata document lists the broker back, for a name to be read with on
    /// this machine. Whether every one was kept: one left out is asked again at the next
    /// report, since its document may not be served yet, and none is kept when the file
    /// cannot be written.
    pub(crate) async fn keep_addresses(&self, addresses: &[String]) -> std::io::Result<bool> {
        let kept = self.remote.confirmed(&self.broker, addresses).await;
        (self.tunnels).keep_addresses(&self.registration.tunnel, &kept)?;
        Ok(kept.len() == addresses.len())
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
            .remote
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
        self.remote.call(call).await
    }

    /// The role's credentials. Others are asked for at half of their time, so that
    /// there is time for AWS when it does not answer. Whether AWS asks with them for
    /// another key of the node's is kept for [`change_key`](Node::change_key).
    pub(crate) async fn credentials(&self) -> Result<Credentials, Error> {
        let mut kept = self.credentials.lock().await;
        if let Some(credentials) = &*kept
            && credentials.given.elapsed() < credentials.lifetime / 2
        {
            return Ok(credentials.clone());
        }
        let role = self.role(&mut *self.keys.lock().await).await;
        // Until a key is made, whatever AWS answers meanwhile.
        if let Ok(Credentials { rotate: true, .. }) = &role {
            self.asked.store(true, Ordering::Relaxed);
        }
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
    /// that AWS may have taken in place of it, it asks with that one first, and keeps it
    /// once AWS takes it. It never drops that key for an answer to it: AWS may take it
    /// later (`docs/research/2026-12-04-aws-session-behaviour.md`, fact 6), so where AWS
    /// takes the other one, it is told of this one again.
    async fn role(&self, keys: &mut Keys) -> Result<Credentials, Error> {
        if let Some(next) = &keys.next
            && let Ok(credentials) = self.role_with(next).await
        {
            keys.current = keys.next.take().expect("it is there");
            self.keep_or_settle_later(keys);
            self.know_unknown(false);
            self.settle(Event::KeyChanged);
            return Ok(credentials);
        }
        let answer = self.role_with(&keys.current).await;
        let unknown = answer
            .as_ref()
            .is_err_and(|refusal| refusal.says(NODE_UNKNOWN.0, NODE_UNKNOWN.1));
        self.know_unknown(unknown);
        if answer.is_ok() && keys.next.is_some() {
            self.not_taken.store(true, Ordering::Relaxed);
        }
        answer
    }

    /// Takes in whether AWS refused the node's own key as it refuses a deregistered node's,
    /// at a request for credentials.
    fn know_unknown(&self, unknown: bool) {
        self.unknown.store(unknown, Ordering::Relaxed);
        let since = self.unknown_since.lock();
        let mut since = since.unwrap_or_else(PoisonError::into_inner);
        if unknown {
            since.get_or_insert_with(Moment::now);
        } else {
            // Any other answer, a fault as well, is not that refusal: it starts again.
            *since = None;
        }
    }

    fn settle(&self, event: Event) {
        let mut settled = self.settled.lock().unwrap_or_else(PoisonError::into_inner);
        settled.push(event);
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

    /// Makes the node a new key when AWS asked for one with the credentials it gave
    /// last, or once where it is to make one anyway, and has AWS take its public half, as
    /// AWS's agent does: the call is signed with the key that AWS has. What became of the
    /// key is told, and nothing is when no new key was asked for.
    ///
    /// The new key is kept before AWS is told of it, and the old one until AWS has taken
    /// the new one, so that a process that stops at any point leaves a key that AWS takes
    /// (`Registration`'s `next_private_key`). Where it is not known whether AWS took it,
    /// both are kept, and the next credentials settle which. Nothing waits for it but
    /// credentials that are due.
    pub(crate) async fn change_key(&self) -> Option<Event> {
        let forced = self.new_key.swap(false, Ordering::Relaxed);
        let asked = self.asked.swap(false, Ordering::Relaxed);
        let not_taken = self.not_taken.swap(false, Ordering::Relaxed);
        if !asked && !forced && !not_taken {
            return None;
        }
        let mut keys = self.keys.lock().await;
        let (public, again) = match &keys.next {
            // AWS has the node's key and not this one, which it is told of again.
            Some(next) if not_taken => (next.public(), true),
            // AWS may have taken it already: the next credentials settle that first.
            Some(_) => {
                self.new_key.fetch_or(forced, Ordering::Relaxed);
                self.asked.fetch_or(asked, Ordering::Relaxed);
                return None;
            }
            None if !asked && !forced => return None,
            None => {
                let made = tokio::task::spawn_blocking(NodeKey::generate).await;
                let made = match made {
                    Ok(made) => made,
                    Err(error) => {
                        let error = Error::Unexpected(error.to_string());
                        return Some(Event::KeyNotChanged(error));
                    }
                };
                let public = made.public();
                keys.next = Some(made);
                if let Err(error) = self.keep(&keys) {
                    keys.next = None;
                    let why = format!("the new key could not be kept: {error}");
                    return Some(Event::KeyNotChanged(Error::Unexpected(why)));
                }
                (public, false)
            }
        };
        let identity = Identity::Node {
            instance_id: self.instance_id(),
            key: &keys.current,
        };
        let body = json!({"NewPublicKey": public, "NewPublicKeyType": "Rsa"});
        let answer = self
            .call("UpdateManagedInstancePublicKey", Some(identity), body)
            .await;
        Some(match answer {
            Ok(_) => {
                keys.current = keys.next.take().expect("it is there");
                self.keep_or_settle_later(&keys);
                Event::KeyChanged
            }
            // AWS did not take it. One told again may be one it took before, whatever
            // it says now, so that one is kept: how soon AWS uses a key it took is not
            // measured (`docs/research/2026-12-04-aws-session-behaviour.md`, fact 6).
            Err(error @ Error::Refused { .. }) if !again => {
                keys.next = None;
                self.keep_or_settle_later(&keys);
                Event::KeyNotChanged(error)
            }
            Err(error) => Event::KeyUnsettled(error),
        })
    }

    /// Writes the node's keys into its registration where it can. Where it cannot, the
    /// registration holds both keys or the one AWS has, and the next run asks with both
    /// and keeps the one AWS takes.
    fn keep_or_settle_later(&self, keys: &Keys) {
        let _ = self.keep(keys);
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
