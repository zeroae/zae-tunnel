//! What serves the sessions of one tunnel: the agent's driver of a core.

use std::{
    collections::BTreeMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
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
    driver::{self, Driver, Happened, Stream},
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

/// What is read of a connection at once.
const PIECE: usize = 16 * 1024;

/// What serves a tunnel's sessions, each of which a client started.
///
/// It is where a tunnel is enforced: whoever started a session, its core lets in none
/// but the holder of a valid grant of the broker's, and its streams lead nowhere but to
/// the targets of the box's own list.
pub struct Server {
    name: String,
    instance_id: String,
    tunnel: String,
    key: EncryptionKey,
    broker: Broker,
    service: Service,
    settings: Settings,
    report: Report,
    list: Arc<OwnList>,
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

type Asking<'a> = Pin<Box<dyn Future<Output = Known> + Send + 'a>>;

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
        let session_id = started.session_id.clone();
        let mut known = self.known().clone();
        let role = Role::Agent {
            version: AGENT_VERSION.into(),
            instance_id: self.instance_id.clone(),
            session_id: started.session_id,
            properties: started.properties,
            tunnel: self.tunnel.clone(),
            key: self.key.secret(),
            grant_keys: known.keys.clone(),
            mappings: self.list.names(),
        };
        // The link keeps the session, which ends when its client or AWS ends it.
        let (_link, mut driver) = driver::session(role, self.settings.tunnel.clone());
        let (mut socket, token) = open(driver.client_id()).await?;
        driver.handle(Input::Connected { token: &token });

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
                        asking = Some(Box::pin(self.ask_for_keys(known.asked)));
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
                now = async { asking.as_mut().expect("it is there").await }, if asking.is_some() => {
                    asking = None;
                    known = now;
                    driver.handle(Input::GrantKeys(known.keys.clone()));
                }
                changed = mappings.changed(), if listed => {
                    // Who says what they are is gone, and the tunnel is about to stop.
                    listed = changed.is_ok();
                    self.list_anew(&driver, &mut mappings);
                }
                Some(_) = streams.join_next() => {}
            }
        };
        let over = matches!(
            ended,
            tunnel::Error::Session(session::Error::Lost | session::Error::ChannelClosed(_))
        );
        let why = words(&ended.to_string());
        self.say(match open {
            true => Event::SessionEnded(why),
            false => Event::SessionRefused(why),
        });
        // The streams know, and have what came in.
        drop(driver);
        let drained = async { while streams.join_next().await.is_some() {} };
        let ended = async {
            if over {
                return;
            }
            let frame = session::terminating(driver::now(), &session_id, &mut driver::random);
            if socket.send(frame).await.is_ok() {
                sleep(self.settings.settle).await;
            }
            socket.close().await;
        };
        tokio::join!(timeout(DRAINING, drained), ended).0.ok();
        Ok(())
    }

    /// Gives a session's core the mappings that there are now.
    fn list_anew(&self, driver: &Driver, mappings: &mut watch::Receiver<Option<Mappings>>) {
        let names = mappings.borrow_and_update().as_ref().map(Mappings::names);
        if let Some(names) = names {
            driver.handle(Input::Mappings(names));
        }
    }

    /// Asks the broker for its keys, until it has them, where they were asked for `asked`
    /// times when some turned out to be missing. Whoever waits for them meanwhile has
    /// them too.
    async fn ask_for_keys(&self, asked: u64) -> Known {
        let mut backoff = Backoff::new(self.settings.retry);
        let mut told = None;
        loop {
            let error = {
                let _asking = self.asking.lock().await;
                let known = self.known().clone();
                if known.asked > asked {
                    return known;
                }
                match self.service.grant_keys(&self.broker).await {
                    Ok(keys) => {
                        let mut known = self.known();
                        known.keys = keys;
                        known.asked += 1;
                        return known.clone();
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

    fn say(&self, event: Event) {
        (self.report)(&self.name, &event);
    }
}

/// Connects a stream to its mapping's target, and carries it until both ways are done.
/// What becomes of one end becomes of the other.
async fn carry(stream: Stream, list: &OwnList, mapping: &str) {
    // What the box decided since the core was told of it.
    let Some(target) = list.target(mapping) else {
        return stream.refuse(Refusal::MappingUnknown);
    };
    let Some(connection) = connect(&target).await else {
        return stream.reset();
    };
    let mut local = Local {
        connection,
        whole: false,
    };
    let (reader, writer) = local.connection.split();
    let inward = async {
        let copied = copy(&stream, writer).await;
        // A session that is over resets no stream, and what it left is read before this.
        copied.inspect_err(|_| stream.reset())
    };
    let outward = async {
        let copied = copy(reader, &stream).await;
        copied.inspect_err(|_| stream.reset())
    };
    let (inward, outward) = tokio::join!(inward, outward);
    local.whole = inward.is_ok() && outward.is_ok();
}

async fn connect(target: &LocalTarget) -> Option<TcpStream> {
    let address = (target.host.as_str(), target.port.get());
    let connection = timeout(CONNECTING, TcpStream::connect(address)).await;
    let connection = connection.ok()?.ok()?;
    // An app's small messages wait for nothing.
    let _ = connection.set_nodelay(true);
    Some(connection)
}

/// Copies one way to its end, and ends the other there.
async fn copy(
    mut from: impl AsyncRead + Unpin,
    mut to: impl AsyncWrite + Unpin,
) -> std::io::Result<()> {
    let mut buffer = vec![0; PIECE];
    loop {
        match from.read(&mut buffer).await? {
            0 => return to.shutdown().await,
            count => to.write_all(&buffer[..count]).await?,
        }
    }
}

/// A connection to an app.
struct Local {
    connection: TcpStream,
    /// Both ways of it came to their ends.
    whole: bool,
}

impl Drop for Local {
    /// An app is not to take what was cut short for all of it.
    fn drop(&mut self) {
        if !self.whole {
            let _ = self.connection.set_zero_linger();
        }
    }
}
