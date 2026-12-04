//! What serves the sessions of one tunnel: the agent's driver of a core.

use std::{
    collections::BTreeMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use tokio::{
    net::TcpStream,
    sync::{Mutex as AsyncMutex, watch},
    task::JoinSet,
    time::{sleep, timeout},
};
use zae_tunnel_core::{
    grant::{Keys, Refusal},
    session,
    tunnel::{self, Input, Role},
};
use zae_tunnel_native::{
    Broker, WebSocket,
    driver::{self, Driver, Happened, Link, Stream},
};
use zae_tunnel_types::{LocalTarget, Mappings};

use crate::{
    AGENT_VERSION, Error, Event, NotAKey, OwnList, Registration, Report, Service, Settings,
    clock::{Backoff, wait},
    error::words,
    key::EncryptionKey,
};

/// How long a connection to a mapping's target may take.
const CONNECTING: Duration = Duration::from_secs(10);

/// How long the target of a stream has to take what came in before the session ended.
const DRAINING: Duration = Duration::from_secs(10);

/// What serves a tunnel's sessions, each of which a client started.
///
/// It is where a tunnel is enforced: whoever started a session, its core lets in none
/// but the holder of a valid grant of the broker's, and its streams lead nowhere but to
/// the targets of the box's own list. A session with no tunnel layer leads to the one of
/// them that it names, and only where the box turned [plain access](OwnList#plain-access)
/// to it on.
pub struct Server {
    name: String,
    pub(crate) instance_id: String,
    tunnel: String,
    key: EncryptionKey,
    broker: Broker,
    service: Service,
    pub(crate) settings: Settings,
    report: Report,
    pub(crate) list: Arc<OwnList>,
    /// The mappings that the tunnel has now, as it was told of them.
    mappings: watch::Receiver<Option<Mappings>>,
    keys: Mutex<Known>,
    /// Held while the keys are asked for, which is done once for all who wait for them.
    asking: AsyncMutex<()>,
}

/// The broker's keys, and how often they were asked for.
#[derive(Clone, Default)]
struct Known {
    keys: Keys,
    asked: u64,
}

/// A session that was started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Started {
    pub session_id: String,
    /// What the session's document says of the port.
    pub properties: BTreeMap<String, String>,
}

type Asking<'a> = Pin<Box<dyn Future<Output = Keys> + Send + 'a>>;

impl Server {
    /// `mappings` says what changed in the list. `Err` says what of the registration is
    /// none.
    pub fn new(
        registration: &Registration,
        service: Service,
        settings: Settings,
        report: Report,
        list: Arc<OwnList>,
        mappings: watch::Receiver<Option<Mappings>>,
    ) -> Result<Server, String> {
        let key = EncryptionKey::parse(&registration.encryption_key);
        let broker = Broker::parse(&registration.broker).map_err(|error| error.to_string())?;
        Ok(Server {
            name: registration.name.as_str().to_owned(),
            instance_id: registration.instance_id.clone(),
            tunnel: registration.tunnel.as_str().to_owned(),
            key: key.map_err(|error: NotAKey| error.to_string())?,
            broker,
            service,
            settings,
            report,
            list,
            mappings,
            keys: Mutex::default(),
            asking: AsyncMutex::default(),
        })
    }

    /// Serves a session until it ends. `open` is given the id that the session's channel
    /// is asked for with, and gives the channel and its token. `Err` is where it could
    /// not.
    pub async fn serve<O, F>(&self, started: Started, open: O) -> Result<(), Error>
    where
        O: FnOnce(String) -> F,
        F: Future<Output = Result<(WebSocket, String), Error>>,
    {
        if self.list.plain_mapping(&started.properties).is_some() {
            return self.serve_either(started, open).await;
        }
        let role = self.role(&started);
        let (link, driver) = driver::session(role, self.settings.tunnel.clone());
        let (socket, token) = open(driver.client_id()).await?;
        driver.handle(Input::Connected { token: &token });
        self.serve_tunnel(started.session_id, (link, driver), socket)
            .await;
        Ok(())
    }

    /// The agent's end of a session with the tunnel layer.
    pub(crate) fn role(&self, started: &Started) -> Role {
        Role::Agent {
            version: AGENT_VERSION.into(),
            instance_id: self.instance_id.clone(),
            session_id: started.session_id.clone(),
            properties: started.properties.clone(),
            tunnel: self.tunnel.clone(),
            key: self.key.secret(),
            grant_keys: self.known().keys.clone(),
            mappings: self.list.names(),
        }
    }

    /// Serves a session with the tunnel layer until it ends.
    pub(crate) async fn serve_tunnel(
        &self,
        session_id: String,
        // The link keeps the session, which ends when its client or AWS ends it.
        (_link, mut driver): (Link, Driver),
        mut socket: WebSocket,
    ) {
        let mut rate_cap = self.settings.configuration.rate_cap();
        driver.handle(Input::RateCap(*rate_cap.borrow_and_update()));
        let mut mappings = self.mappings.clone();
        let mut listed = true;
        let mut asking: Option<Asking<'_>> = None;
        let mut streams = JoinSet::new();
        let mut open = false;
        let ended = loop {
            tokio::select! {
                happened = driver.next(Some(&mut socket)) => match happened {
                    Happened::Event(tunnel::Event::Open { .. }) => {
                        open = true;
                        self.say(Event::SessionOpen);
                    }
                    Happened::Event(tunnel::Event::GrantKeysNeeded) => {
                        let asked = self.known().asked;
                        asking = Some(Box::pin(self.ask_for_keys(asked)));
                    }
                    Happened::Event(_) | Happened::Unused => {}
                    Happened::Opened { stream, mapping } => {
                        let list = self.list.clone();
                        streams.spawn(async move { carry(stream, &list, &mapping).await });
                    }
                    // A session goes on over another connection once there is something
                    // to ask for one with.
                    Happened::Reconnect => driver.handle(Input::Lost),
                    Happened::Ended(error) => break error,
                },
                keys = async { asking.as_mut().expect("it is there").await }, if asking.is_some() => {
                    asking = None;
                    driver.handle(Input::GrantKeys(keys));
                }
                changed = mappings.changed(), if listed => {
                    // Who says what they are is gone, and the tunnel is about to stop.
                    listed = changed.is_ok();
                    self.list_anew(&driver, &mut mappings);
                }
                Ok(()) = rate_cap.changed() => {
                    driver.handle(Input::RateCap(*rate_cap.borrow_and_update()));
                }
                Some(_) = streams.join_next() => {}
            }
        };
        let over = matches!(&ended, tunnel::Error::Session(error) if is_over(error));
        let why = words(&ended.to_string());
        self.say(match open {
            true => Event::SessionEnded(why),
            false => Event::SessionRefused(why),
        });
        // The streams know, and have what came in.
        drop(driver);
        self.end(&session_id, socket, over, streams).await;
    }

    /// Ends a session, whose streams have what came in. AWS is told of it, unless it is
    /// over.
    pub(crate) async fn end(
        &self,
        session_id: &str,
        mut socket: WebSocket,
        over: bool,
        mut streams: JoinSet<()>,
    ) {
        let drained = async { while streams.join_next().await.is_some() {} };
        let ended = async {
            if over {
                return;
            }
            let frame = session::terminating(driver::now(), session_id, &mut driver::random);
            if socket.send(frame).await.is_ok() {
                sleep(self.settings.settle).await;
            }
            socket.close().await;
        };
        tokio::join!(timeout(DRAINING, drained), ended).0.ok();
    }

    /// Gives a session's core the mappings that there are now.
    fn list_anew(&self, driver: &Driver, mappings: &mut watch::Receiver<Option<Mappings>>) {
        let names = mappings.borrow_and_update().as_ref().map(Mappings::names);
        if let Some(names) = names {
            driver.handle(Input::Mappings(names));
        }
    }

    /// Asks the broker for its keys, until it has them, where they had been asked for
    /// `asked` times when one turned out to be missing. Whoever waits for them meanwhile
    /// has them too.
    async fn ask_for_keys(&self, asked: u64) -> Keys {
        let mut backoff = Backoff::new(self.settings.retry);
        let mut told = None;
        loop {
            let error = {
                let _asking = self.asking.lock().await;
                let known = self.known().clone();
                if known.asked > asked {
                    return known.keys;
                }
                match self.service.grant_keys(&self.broker).await {
                    Ok(keys) => {
                        let mut known = self.known();
                        known.keys = keys.clone();
                        known.asked += 1;
                        return keys;
                    }
                    Err(error) => error,
                }
            };
            if told.as_ref() != Some(&error) {
                self.say(Event::KeysUnknown(error.clone()));
                told = Some(error.clone());
            }
            wait(backoff.next(self.settings.longest(&error))).await;
        }
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.keys.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn say(&self, event: Event) {
        (self.report)(&self.name, &event);
    }
}

/// Connects a stream to its mapping's target, and carries it until both ways are done.
async fn carry(stream: Stream, list: &OwnList, mapping: &str) {
    // What the box decided since the core was told of it.
    let Some(target) = list.target(mapping) else {
        return stream.refuse(Refusal::MappingUnknown);
    };
    let Some(connection) = connect(&target).await else {
        return stream.reset();
    };
    // Both ends know of an error.
    let _ = zae_tunnel_native::carry(&stream, connection).await;
}

/// Whether a session that ended so is over for AWS, too.
pub(crate) fn is_over(error: &session::Error) -> bool {
    matches!(
        error,
        session::Error::Lost | session::Error::ChannelClosed(_)
    )
}

pub(crate) async fn connect(target: &LocalTarget) -> Option<TcpStream> {
    let address = (target.host.as_str(), target.port.get());
    let connection = timeout(CONNECTING, TcpStream::connect(address)).await;
    connection.ok()?.ok()
}
