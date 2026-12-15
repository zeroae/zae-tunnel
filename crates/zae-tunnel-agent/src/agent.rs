//! All of the tunnels of a person on this machine, in one process.

use std::{
    collections::{HashMap, HashSet},
    fmt,
    fs::{File, TryLockError},
    io,
    num::NonZeroU64,
    path::Path,
    sync::Arc,
    time::Duration,
};

use tokio::{sync::watch, task::JoinHandle, time::timeout};
use zae_tunnel_core::tunnel;
use zae_tunnel_native::files::private_folder;
use zae_tunnel_types::{Services, TunnelId};

use crate::{
    Configuration, Encryption, Error, OwnList, Registration, Remote, Served, Serving, Tunnels,
    clock::wait, node::Node, server::Server, tunnel::Tunnel, version::VERSION,
};

/// How long a stopped tunnel may take to say so to AWS's service.
const GOODBYE: Duration = Duration::from_secs(3);

/// How long AWS refuses a tunnel's node as deregistered, at every attempt, before the agent
/// removes the tunnel's registration from the device. It is the only answer of AWS that
/// means the node is gone (`docs/research/2026-12-04-aws-session-behaviour.md`, fact 5),
/// and it is given many times over this long, so that no one refusal removes anything.
const DEREGISTERED: Duration = Duration::from_secs(10 * 60);

/// How long the agent waits, and for what. The default is what it is meant to run with.
#[derive(Clone, Debug)]
pub struct Settings {
    /// Between two looks at which tunnels there are.
    pub look: Duration,
    /// Between two heartbeats.
    pub heartbeat: Duration,
    /// How long a tunnel goes at most without a report, so that it learns of what its owner
    /// asked of its services from elsewhere, which its broker hands it in the answer to one.
    pub ask: Duration,
    /// How long a control channel may be silent before it is asked whether it is there,
    /// and then before it is taken as lost.
    pub quiet: Duration,
    pub patience: Duration,
    /// Before the first attempt after one that failed. Each that follows takes twice as
    /// long, up to the one or the other of the next two.
    pub retry: Duration,
    /// What an attempt waits at most after AWS or a broker could not be reached.
    pub unreachable: Duration,
    /// What it waits at most after AWS or a broker refused.
    pub refused: Duration,
    /// How long AWS refuses a session another channel before that session is taken
    /// to have ended.
    pub gone: Duration,
    /// How long AWS has to act on each step of a session's close.
    pub settle: Duration,
    /// How long AWS refuses a tunnel's node as deregistered, at every attempt, before the
    /// agent removes the tunnel's registration from the device, as `zae-tunnel delete` does
    /// there where AWS no longer knows the node.
    pub deregistered: Duration,
    /// What the machine's person sets.
    pub configuration: Configuration,
    /// What the agent serves, which it says after each look where that is another now, and
    /// after its first. It is nothing before then.
    pub serving: watch::Sender<Option<Serving>>,
    /// Whether each tunnel's node makes itself a new key once it starts, as when AWS asks
    /// for one, which nobody has seen AWS do yet. It is for a check against AWS's service.
    pub new_key: bool,
    /// Of each session's core. Its `away` is how long the client of a session with the
    /// tunnel layer may not be heard before the agent ends the session, since AWS does not
    /// end one whose client is gone while the agent holds its channel:
    /// `docs/research/2026-12-04-aws-session-behaviour.md`.
    pub tunnel: tunnel::Settings,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            look: Duration::from_secs(2),
            // As AWS's agent does. A node without one for longer is offline.
            heartbeat: Duration::from_secs(5 * 60),
            // Each costs a call of the broker, and its owner waits for no longer than this
            // and a little more to hear what the device answered.
            ask: Duration::from_secs(20),
            // AWS closes a channel that is silent for longer.
            quiet: Duration::from_secs(54),
            patience: Duration::from_secs(10),
            retry: Duration::from_secs(1),
            unreachable: Duration::from_secs(60),
            refused: Duration::from_secs(15 * 60),
            gone: Duration::from_secs(5 * 60),
            settle: Duration::from_secs(1),
            deregistered: DEREGISTERED,
            configuration: Configuration::default(),
            serving: watch::Sender::new(None),
            new_key: false,
            tunnel: tunnel::Settings::default(),
        }
    }
}

impl Settings {
    pub(crate) fn longest(&self, error: &Error) -> Duration {
        match error {
            Error::Refused { .. } => self.refused,
            Error::Unreachable(_) | Error::Unexpected(_) => self.unreachable,
        }
    }
}

/// What happens to a tunnel. Nothing in it is a secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// AWS has its node online.
    Online,
    /// It is not, and why. The agent keeps trying.
    Offline(Error),
    /// Its registration is gone from this machine, and the agent runs it no more.
    Removed,
    /// AWS no longer knows its node, as after its owner removed it through its broker
    /// while the agent was stopped, and so its broker cannot be asked. The agent keeps
    /// trying, and removes the tunnel's registration from this machine once AWS has refused
    /// its node so at every attempt for `within`. `called` is the tunnel's full name, for
    /// `zae-tunnel delete`, which removes it from the device now: a bare name may be
    /// another broker's tunnel.
    NodeUnknown { called: String, within: Duration },
    /// Its owner removed it through its broker, as the broker says once AWS refuses its
    /// node. The agent runs it no more, and removes its registration from this machine.
    RemovedThroughBroker,
    /// AWS refused its node as deregistered at every attempt for `after`, so its broker
    /// could not be told. The agent runs it no more, and removes its registration from this
    /// machine, as `zae-tunnel delete` does there.
    RemovedNodeUnknown { called: String, after: Duration },
    /// What this machine keeps of it cannot be read, and why.
    Unreadable(String),
    /// The device's list of its services cannot be read, and why. It is served by the last
    /// one that could, which says what it requires of its sessions' encryption too, or,
    /// where none could yet, with no service and the hybrid key exchange.
    ServicesUnreadable(String),
    /// The list can be read again.
    ServicesRead,
    /// Its broker took a report of the encryption protocols that it now accepts, as its
    /// device requires of them: once after each change, and at its first report where that
    /// is the hybrid key exchange. It took the change up before then, and the sessions of
    /// another protocol have ended.
    Encryption(Encryption),
    /// A client of the tunnel's owner has a session open.
    SessionOpen,
    /// A plain session has this service open to it, with no encryption and no grant, since
    /// the device turned plain access to it on.
    PlainSessionOpen(String),
    /// Somebody started a session and is let nowhere, and why. Only a client that the
    /// broker vouched for is told that.
    SessionRefused(String),
    /// A session that was open has ended, and why.
    SessionEnded(String),
    /// AWS did not open the channel of one that was to be served.
    SessionNotOpened(Error),
    /// A session was turned away, since this machine's clock reads a time before the
    /// earliest that a clock that is right reads, as the reason says. An agent with such a
    /// clock would take a grant that has expired as one that holds.
    WrongClock(String),
    /// The broker's keys cannot be had, and why. A grant that names one that is not known
    /// waits for them.
    KeysUnknown(Error),
    /// Somebody started a session of this type, and the agent closed it.
    SessionClosed(String),
    /// Likewise, and it could not be closed.
    SessionNotClosed(Error),
    /// The most bytes a second that each session sends to its client is another now, or
    /// there is no such cap any more. It is told of the machine, as the next two are.
    RateCap(Option<NonZeroU64>),
    /// The machine's configuration cannot be read, and why. The last that could is used.
    ConfigurationUnreadable(String),
    /// It can be read again.
    ConfigurationRead,
    /// AWS sent something that this agent does not act on.
    Ignored(String),
    /// Its node has a new key, which AWS took in place of the one it had, as AWS asked.
    KeyChanged,
    /// Its node keeps the key it has, since AWS did not take a new one, and why. It makes
    /// another when AWS asks again.
    KeyNotChanged(Error),
    /// It is not known whether AWS took a new key of its node, and why: AWS did not
    /// answer, or refused that key when it was sent again, having perhaps taken it the
    /// first time. The node keeps both, asks for credentials with both, and sends the new
    /// one again while AWS takes only the old one.
    KeyUnsettled(Error),
    /// Its broker does not have what the tunnel reports, and why. The agent keeps
    /// trying, and the tunnel is online or not as before.
    NotReported(Error),
    /// Its broker has it now.
    Reported,
    /// Its broker accepts no agent as old as this one, which runs on.
    UpdateNeeded {
        /// The lowest version that it accepts.
        lowest: String,
    },
}

/// Why a tunnel's registration goes from this machine while the agent runs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Removal {
    /// Its owner removed it through its broker, as the broker says.
    ThroughBroker,
    /// AWS refused its node as deregistered at every attempt for the time that the
    /// settings give.
    NodeUnknown,
}

/// What is told of each event, with the tunnel's name, or its id where its name cannot
/// be read.
pub type Report = Arc<dyn Fn(&str, &Event) + Send + Sync>;

/// What one process holds while it runs the tunnels, so that no second one does.
pub struct Lock(#[expect(dead_code, reason = "it is let go when it is dropped")] File);

impl Lock {
    /// `None` while another process has it.
    pub fn take(file: &Path) -> io::Result<Option<Lock>> {
        if let Some(folder) = file.parent() {
            private_folder(folder)?;
        }
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(file)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Lock(file))),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }
}

/// Runs every tunnel that is registered here, and each that is registered meanwhile,
/// until `stop` is done. What fails for one of them is told of, and tried again; it
/// stops no other.
pub async fn run(
    tunnels: &Tunnels,
    remote: &Remote,
    settings: &Settings,
    report: Report,
    stop: impl Future<Output = ()>,
) {
    let mut agent = Agent {
        tunnels,
        remote,
        settings,
        report,
        running: HashMap::new(),
        unreadable: HashMap::new(),
        unlisted: None,
        removed: HashSet::new(),
    };
    let mut stop = std::pin::pin!(stop);
    loop {
        agent.look();
        tokio::select! {
            () = wait(settings.look) => {}
            () = &mut stop => break,
        }
    }
    agent.stop().await;
}

struct Agent<'a> {
    tunnels: &'a Tunnels,
    remote: &'a Remote,
    settings: &'a Settings,
    report: Report,
    running: HashMap<TunnelId, Running>,
    /// What was said of those that cannot be read, so that it is said once.
    unreadable: HashMap<TunnelId, String>,
    /// Likewise of their folder.
    unlisted: Option<String>,
    /// Those that were removed while they ran, and whose registrations are still there.
    removed: HashSet<TunnelId>,
}

struct Running {
    registration: Registration,
    /// The device's list of its services, and what it is told of it: nothing before the
    /// first look at that.
    list: Arc<OwnList>,
    services: watch::Sender<Option<Services>>,
    /// What the tunnel requires of its sessions' encryption, as its last look found it.
    encryption: watch::Sender<Encryption>,
    /// What was said of a list that cannot be read, so that it is said once.
    unreadable: Option<String>,
    /// The tunnel stops when this says so, or is gone.
    stop: watch::Sender<bool>,
    /// Why it is to be removed, once it is.
    removed: watch::Receiver<Option<Removal>>,
    task: JoinHandle<()>,
}

impl Running {
    /// Takes up the services that are there now. While they cannot be read, the ones
    /// before them stay, of which there are none at first.
    fn look(&mut self, report: &Report) {
        let now = match self.list.look() {
            None => return,
            Some(now) => now.map_err(|error| error.to_string()),
        };
        let name = self.registration.name.as_str();
        let now = match now {
            Ok(now) => now,
            Err(why) => {
                if self.unreadable.as_ref() != Some(&why) {
                    report(name, &Event::ServicesUnreadable(why.clone()));
                    self.unreadable = Some(why);
                }
                self.services.send_if_modified(|services| {
                    let first = services.is_none();
                    services.get_or_insert_default();
                    first
                });
                return;
            }
        };
        if self.unreadable.take().is_some() {
            report(name, &Event::ServicesRead);
        }
        let (now, encryption) = now;
        self.encryption.send_if_modified(|before| {
            let changed = *before != encryption;
            *before = encryption;
            changed
        });
        self.services.send_if_modified(|services| {
            let now = Some(now);
            let changed = *services != now;
            *services = now;
            changed
        });
    }
}

impl Agent<'_> {
    /// Takes up what the machine's person set, and the tunnels that are there now, and
    /// says what it serves then.
    fn look(&mut self) {
        self.take_up();
        let mut tunnels: Vec<_> = self
            .running
            .iter()
            .map(|(id, running)| Served {
                tunnel: id.clone(),
                name: running.registration.name.clone(),
                broker: running.registration.broker.clone(),
                services: running.services.borrow().clone().unwrap_or_default(),
                encryption: *running.encryption.borrow(),
            })
            .collect();
        let order = |it: &Served| {
            (
                it.broker.clone(),
                it.name.clone(),
                it.tunnel.as_str().to_owned(),
            )
        };
        tunnels.sort_by_key(order);
        let now = Some(Serving {
            rate_cap: self.settings.configuration.current_rate_cap(),
            tunnels,
        });
        self.settings.serving.send_if_modified(|serving| {
            let changed = *serving != now;
            *serving = now;
            changed
        });
    }

    fn take_up(&mut self) {
        for event in self.settings.configuration.look() {
            (self.report)("this machine", &event);
        }
        self.forget_removed();
        let kept = match self.tunnels.list() {
            Ok(kept) => kept,
            // What runs, runs on.
            Err(error) => return self.unlisted(error.to_string()),
        };
        self.unlisted = None;
        let gone = |id: &TunnelId| !kept.iter().any(|(kept, _)| kept == id);
        self.unreadable.retain(|id, _| !gone(id));
        self.removed.retain(|id| !gone(id));
        self.running.retain(|id, running| {
            let gone = gone(id);
            if gone {
                (self.report)(running.registration.name.as_str(), &Event::Removed);
            }
            !gone
        });
        for (id, registration) in kept {
            let started = registration.and_then(|registration| self.start(&id, registration));
            match started {
                Ok(()) => {
                    self.unreadable.remove(&id);
                }
                // What ran before its file became unreadable runs on.
                Err(why) if self.unreadable.get(&id) != Some(&why) => {
                    (self.report)(id.as_str(), &Event::Unreadable(why.clone()));
                    self.unreadable.insert(id, why);
                }
                Err(_) => {}
            }
        }
    }

    /// Stops the tunnels that were removed through their broker, or whose node AWS has
    /// refused as deregistered for the time that the settings give, and removes their
    /// registrations. One whose registration stays is not started again.
    fn forget_removed(&mut self) {
        let removed = self.running.iter();
        let removed = removed.filter_map(|(id, it)| Some((id.clone(), (*it.removed.borrow())?)));
        let removed: Vec<_> = removed.collect();
        for (id, removal) in removed {
            let Some(running) = self.running.remove(&id) else {
                continue;
            };
            let name = running.registration.name.as_str();
            if removal == Removal::ThroughBroker {
                (self.report)(name, &Event::RemovedThroughBroker);
            }
            if let Err(error) = self.tunnels.remove(&id) {
                let why = format!("its registration could not be removed: {error}");
                (self.report)(name, &Event::Unreadable(why.clone()));
                self.unreadable.insert(id.clone(), why);
                self.removed.insert(id);
                continue;
            }
            // It says that the tunnel's keys are gone, so only once they are.
            if removal == Removal::NodeUnknown {
                let called = full_name(&running.registration);
                let after = self.settings.deregistered;
                (self.report)(name, &Event::RemovedNodeUnknown { called, after });
            }
        }
    }

    fn unlisted(&mut self, why: String) {
        if self.unlisted.as_ref() != Some(&why) {
            (self.report)("the tunnels", &Event::Unreadable(why.clone()));
            self.unlisted = Some(why);
        }
    }

    /// Starts a tunnel, unless it runs as it is registered.
    fn start(&mut self, id: &TunnelId, registration: Registration) -> Result<(), String> {
        if self.removed.contains(id) {
            return Ok(());
        }
        if let Some(running) = self.running.get_mut(id)
            // Its node changes its own keys as it runs.
            && running.registration.same_node(&registration)
            && !running.task.is_finished()
        {
            running.look(&self.report);
            return Ok(());
        }
        let node = Node::new(
            self.remote.clone(),
            registration.clone(),
            self.tunnels.clone(),
        )?;
        let node = if self.settings.new_key {
            node.with_new_key()
        } else {
            node
        };
        // Of one before it, what it had.
        let before = self.running.remove(id);
        let (list, unreadable, current) = match before {
            Some(before) => {
                let current = before.services.borrow().clone();
                (before.list, before.unreadable, current)
            }
            None => (Arc::new(self.tunnels.services(id)), None, None),
        };
        let (services, changed) = watch::channel(current);
        // Before the tunnel does anything, as the list stands or as it last could be read.
        let (encryption, required) = watch::channel(list.encryption());
        let server = Server::new(
            &registration,
            self.remote.clone(),
            self.settings.clone(),
            self.report.clone(),
            list.clone(),
            changed.clone(),
            required,
        )?;
        let tunnel = Arc::new(Tunnel::new(
            registration.name.clone(),
            full_name(&registration),
            node,
            server,
            self.settings.clone(),
            self.report.clone(),
            changed,
        ));
        let (stop, stopped) = watch::channel(false);
        let (removing, removed) = watch::channel(None);
        let mut running = Running {
            registration,
            list,
            services,
            encryption,
            unreadable,
            stop,
            removed,
            task: tokio::spawn(tunnel.run(stopped, removing)),
        };
        // Before the tunnel does anything.
        running.look(&self.report);
        self.running.insert(id.clone(), running);
        Ok(())
    }

    async fn stop(self) {
        for running in self.running.values() {
            running.stop.send_replace(true);
        }
        let _ = timeout(GOODBYE, async {
            for running in self.running.into_values() {
                let _ = running.task.await;
            }
        })
        .await;
    }
}

/// A tunnel's full name, `BROKER/TUNNEL`, as the command line takes it and names it: its
/// broker's host, or its URL where that is not `https://` (ADR-0001-006, decision 2).
fn full_name(registration: &Registration) -> String {
    let broker = registration.broker.trim_end_matches('/');
    let broker = broker.strip_prefix("https://").unwrap_or(broker);
    format!("{broker}/{}", registration.name)
}

/// A time in words, in whole minutes where it is some.
fn span(time: Duration) -> String {
    let seconds = time.as_secs();
    let (count, unit) = match seconds {
        60.. if seconds.is_multiple_of(60) => (seconds / 60, "minute"),
        _ => (seconds, "second"),
    };
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{plural}")
}

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Event::Online => f.write_str("online"),
            Event::Offline(error) => write!(f, "offline: {error}"),
            Event::Removed => f.write_str("no longer registered on this machine"),
            Event::NodeUnknown { called, within } => write!(
                f,
                "AWS no longer knows its node, as after its owner removed it through its \
                 broker. If AWS refuses it so at every attempt for {}, the agent removes it \
                 from this machine. To remove it now: zae-tunnel delete {called}",
                span(*within)
            ),
            Event::RemovedThroughBroker => {
                f.write_str("removed through its broker, and served no more")
            }
            Event::RemovedNodeUnknown { called, after } => write!(
                f,
                "AWS refused its node at every attempt for {}, as after its owner removed it \
                 through its broker, so its broker could not be told: its keys are gone from \
                 this machine, and it is served no more. If it is still listed, its owner \
                 deletes it where they are signed in: zae-tunnel delete {called}",
                span(*after)
            ),
            Event::Unreadable(why) => write!(f, "does not run: {why}"),
            Event::ServicesUnreadable(why) => write!(
                f,
                "serves the services it had, if any, and requires of their encryption what it \
                 did, or the hybrid key exchange where it had read none: {why}"
            ),
            Event::ServicesRead => f.write_str("its services can be read again"),
            Event::Encryption(Encryption::Hybrid) => f.write_str(
                "requires the hybrid key exchange of every session with the tunnel layer, as its \
                 broker now knows; a plain session has no encryption, whatever it requires",
            ),
            Event::Encryption(Encryption::Any) => f.write_str(
                "takes a session of either encryption protocol, as its broker now knows",
            ),
            Event::SessionOpen => f.write_str("a session is open"),
            Event::PlainSessionOpen(service) => write!(
                f,
                "a plain session to service {service} is open, with no encryption and no grant"
            ),
            Event::SessionRefused(why) => write!(f, "let nobody into a session: {why}"),
            Event::SessionEnded(why) => write!(f, "a session ended: {why}"),
            Event::SessionNotOpened(error) => write!(f, "a session is not served: {error}"),
            Event::WrongClock(why) => write!(f, "a session is not served: {why}"),
            Event::KeysUnknown(error) => {
                write!(
                    f,
                    "cannot get its broker's keys: {}",
                    error.by("the broker")
                )
            }
            Event::SessionClosed(kind) => write!(f, "closed a session of type {kind}"),
            Event::SessionNotClosed(error) => write!(f, "a session is not closed: {error}"),
            Event::RateCap(Some(cap)) => {
                write!(f, "sends at most {cap} bytes a second in a session")
            }
            Event::RateCap(None) => f.write_str("sends with no rate cap"),
            Event::ConfigurationUnreadable(why) => {
                write!(f, "uses the configuration it had, if any: {why}")
            }
            Event::ConfigurationRead => f.write_str("its configuration can be read again"),
            Event::Ignored(kind) => write!(f, "ignored: {kind}"),
            Event::KeyChanged => f.write_str("its node has a new key, which AWS took"),
            Event::KeyNotChanged(error) => {
                write!(f, "its node keeps its key, as AWS took no new one: {error}")
            }
            Event::KeyUnsettled(error) => write!(
                f,
                "it is not known whether AWS took a new key of its node, which keeps both \
                 until AWS takes one: {error}"
            ),
            Event::NotReported(error) => {
                write!(f, "not reported to its broker: {}", error.by("the broker"))
            }
            Event::Reported => f.write_str("reported to its broker"),
            Event::UpdateNeeded { lowest } => write!(
                f,
                "a newer zae-tunnel is needed: this one is {VERSION}, and its broker accepts \
                 {lowest} or newer"
            ),
        }
    }
}
