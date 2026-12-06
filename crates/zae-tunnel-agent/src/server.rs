//! What serves the sessions of one tunnel: the agent's driver of a core.

use std::{
    collections::BTreeMap,
    future::Future,
    pin::{Pin, pin},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use tokio::{
    net::TcpStream,
    sync::{Mutex as AsyncMutex, watch},
    task::JoinSet,
    time::{Instant, sleep, sleep_until, timeout},
};
use zae_tunnel_core::{
    grant::{Keys, Refusal},
    session,
    tunnel::{self, Input, Role},
};
use zae_tunnel_native::{
    Broker, Connection, LastChannel, NotReopened, Reopened, WebSocket,
    driver::{self, Driver, Happened, Link, Stream},
};
use zae_tunnel_types::{LocalTarget, Mappings};

use crate::{
    AGENT_VERSION, Error, Event, NotAKey, OwnList, Registration, Report, Service, Settings,
    clock::{Backoff, Moment, wait},
    error::words,
    key::EncryptionKey,
};

/// Why the agent ends a session whose client it has not heard from for too long.
pub(crate) const UNHEARD: &str = "its client was not heard from for too long";

/// How long a connection to a mapping's target may take.
const CONNECTING: Duration = Duration::from_secs(10);

/// How often a session's first channel is tried.
const ATTEMPTS: u32 = 4;

/// How long the target of a stream has to take what came in before the session ended.
const DRAINING: Duration = Duration::from_secs(10);

/// The longest that the agent waits before it looks again at how long a session's client
/// was not heard. A timer does not run while the machine sleeps.
const LOOK: Duration = Duration::from_secs(60);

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
    /// is asked for with, and gives the channel and its token, and others after it.
    /// `over` is done once AWS says elsewhere that the session ended. `Err` is where it
    /// had no channel.
    pub async fn serve<O, F>(
        &self,
        started: Started,
        open: O,
        over: impl Future<Output = ()> + Send,
    ) -> Result<(), Error>
    where
        O: Fn(String) -> F + Send + Sync,
        F: Future<Output = Result<(WebSocket, String), Error>> + Send,
    {
        if self.list.plain_mapping(&started.properties).is_some() {
            return self.serve_either(started, open, over).await;
        }
        let role = self.role(&started);
        let (link, driver) = driver::session(role, self.settings.tunnel.clone());
        let (socket, token) = self.first_channel(&open, driver.client_id()).await?;
        driver.handle(Input::Connected { token: &token });
        let connection = self.connection(socket, &open, driver.client_id());
        self.serve_tunnel(started.session_id, (link, driver), connection, over)
            .await;
        Ok(())
    }

    /// A session's channel, and the next that `open` gives where that is lost, asked for
    /// with the id of the session's end.
    pub(crate) fn connection<'a, O, F>(
        &'a self,
        socket: WebSocket,
        open: &'a O,
        client_id: String,
    ) -> Connection<'a>
    where
        O: Fn(String) -> F + Send + Sync,
        F: Future<Output = Result<(WebSocket, String), Error>> + Send + 'a,
    {
        let refused = Arc::new(Mutex::new(None));
        Connection::new(socket, move |_| {
            let opening = open(client_id.clone());
            let refused = refused.clone();
            async move { self.reopened(opening.await, &refused) }
        })
    }

    /// When to look again at how long a session's client was not heard, which is now so
    /// long. `None` once that is so long that the session is taken to be gone.
    pub(crate) fn look_again(&self, unheard: Duration) -> Option<Instant> {
        let away = self.settings.tunnel.away;
        let left = away.checked_sub(unheard).filter(|left| !left.is_zero())?;
        Some(Instant::now() + left.min(LOOK))
    }

    /// When first to look at how long a session's client was not heard.
    pub(crate) fn first_look(&self) -> Instant {
        Instant::now() + self.settings.tunnel.away.min(LOOK)
    }

    /// The session's first channel, tried a few times.
    pub(crate) async fn first_channel<O, F>(
        &self,
        open: &O,
        client_id: String,
    ) -> Result<(WebSocket, String), Error>
    where
        O: Fn(String) -> F,
        F: Future<Output = Result<(WebSocket, String), Error>>,
    {
        let mut backoff = Backoff::new(self.settings.retry);
        let mut attempt = 1;
        loop {
            match open(client_id.clone()).await {
                Err(error) if attempt < ATTEMPTS => {
                    attempt += 1;
                    wait(backoff.next(self.settings.longest(&error))).await;
                }
                opened => return opened,
            }
        }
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

    /// Serves a session with the tunnel layer until it ends, over the channel of its
    /// connection and those after it.
    pub(crate) async fn serve_tunnel(
        &self,
        session_id: String,
        // The link keeps the session, which ends when its client or AWS ends it.
        (_link, mut driver): (Link, Driver),
        mut connection: Connection<'_>,
        over: impl Future<Output = ()> + Send,
    ) {
        let mut rate_cap = self.settings.configuration.rate_cap();
        driver.handle(Input::RateCap(*rate_cap.borrow_and_update()));
        let mut over = pin!(over);
        let mut told = false;

        let mut mappings = self.mappings.clone();
        let mut listed = true;
        let mut asking: Option<Asking<'_>> = None;
        let mut streams = JoinSet::new();
        let mut open = false;
        let away = sleep_until(self.first_look());
        let mut away = pin!(away);
        let ended = loop {
            tokio::select! {
                () = &mut away => match self.look_again(driver.unheard()) {
                    Some(at) => away.as_mut().reset(at),
                    None => break None,
                },
                happened = connection.next(&mut driver) => match happened {
                    Happened::Event(tunnel::Event::Open { .. }) => {
                        open = true;
                        self.say(Event::SessionOpen);
                    }
                    Happened::Event(tunnel::Event::GrantKeysNeeded) => {
                        let asked = self.known().asked;
                        asking = Some(Box::pin(self.ask_for_keys(asked)));
                    }
                    Happened::Event(_) | Happened::Unused | Happened::Reconnect => {}
                    Happened::Opened { stream, mapping } => {
                        let list = self.list.clone();
                        streams.spawn(async move { carry(stream, &list, &mapping).await });
                    }
                    Happened::Ended(error) => break Some(error),
                },
                keys = async { asking.as_mut().expect("it is there").await }, if asking.is_some() => {
                    asking = None;
                    driver.handle(Input::GrantKeys(keys));
                }
                () = &mut over, if !told => {
                    told = true;
                    driver.handle(Input::Lost);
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
        let over = matches!(&ended, Some(tunnel::Error::Session(error)) if is_over(error));
        let why = match &ended {
            Some(error) => words(&error.to_string()),
            None => UNHEARD.into(),
        };
        self.say(match open {
            true => Event::SessionEnded(why),
            false => Event::SessionRefused(why),
        });
        let client_id = driver.client_id();
        // The streams know, and have what came in.
        drop(driver);
        self.end((&session_id, &client_id), connection, over, streams)
            .await;
    }

    /// Ends a session, whose streams have what came in, and whose client id is the one its
    /// channels were asked for with. Unless it is over, AWS is told of it over its channel,
    /// or over another where it has none or that one fails: nobody else tells AWS, which
    /// keeps it live meanwhile (`docs/research/2026-12-04-aws-session-behaviour.md`, fact
    /// 1).
    pub(crate) async fn end(
        &self,
        (session_id, client_id): (&str, &str),
        mut connection: Connection<'_>,
        over: bool,
        mut streams: JoinSet<()>,
    ) {
        let drained = async { while streams.join_next().await.is_some() {} };
        let ended = async {
            if over {
                return;
            }
            while let Some(channel) = self.last_channel(&mut connection).await {
                let (mut socket, carried) = match channel {
                    LastChannel::Carried(socket) => (socket, true),
                    LastChannel::Opened { mut socket, token } => {
                        let open = session::reopening(
                            &self.instance_id,
                            client_id,
                            &token,
                            &mut driver::random,
                        );
                        if socket.send(open).await.is_err() {
                            socket.close().await;
                            return;
                        }
                        sleep(self.settings.settle).await;
                        (socket, false)
                    }
                };
                let frame = session::terminating(driver::now(), session_id, &mut driver::random);
                let told = socket.send(frame).await.is_ok();
                if told {
                    sleep(self.settings.settle).await;
                }
                socket.close().await;
                // The channel that it was carried over may be what failed.
                if told || !carried {
                    return;
                }
            }
        };
        tokio::join!(timeout(DRAINING, drained), ended).0.ok();
    }

    /// A channel to end a session on, asked for as often as its first channel is.
    async fn last_channel(&self, connection: &mut Connection<'_>) -> Option<LastChannel> {
        let mut backoff = Backoff::new(self.settings.retry);
        let mut attempt = 1;
        loop {
            match connection.last_channel().await {
                Ok(channel) => return Some(channel),
                Err(NotReopened::NotNow) if attempt < ATTEMPTS => {
                    attempt += 1;
                    wait(backoff.next(self.settings.unreachable)).await;
                }
                Err(_) => return None,
            }
        }
    }

    /// What came of asking for another channel, where `refused` says since when AWS has
    /// refused one. It may be what says that the session ended while the box was away.
    fn reopened(
        &self,
        opened: Result<(WebSocket, String), Error>,
        refused: &Mutex<Option<Moment>>,
    ) -> Reopened {
        let mut refused = refused.lock().unwrap_or_else(PoisonError::into_inner);
        let error = match opened {
            Ok(opened) => {
                *refused = None;
                return Ok(opened);
            }
            Err(error) => error,
        };
        if !matches!(error, Error::Refused { .. }) {
            *refused = None;
            return Err(NotReopened::NotNow);
        }
        let since = refused.get_or_insert_with(Moment::now);
        Err(match since.elapsed() >= self.settings.gone {
            true => NotReopened::Gone,
            false => NotReopened::NotNow,
        })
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
