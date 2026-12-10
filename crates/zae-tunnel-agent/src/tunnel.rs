//! One tunnel, kept online.

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::{Arc, Mutex, PoisonError},
};

use tokio::{
    sync::{Semaphore, oneshot, watch},
    task::JoinSet,
    time::sleep,
};
use zae_tunnel_core::{
    control,
    grant::Protocol,
    session::{Frame, Refusal},
};
use zae_tunnel_native::{
    Incoming, WebSocket,
    driver::{now, random},
};
use zae_tunnel_types::{Answered, Asked, Services, TunnelName, TunnelReport};

use crate::{
    AGENT_VERSION, Encryption, Error, Event, Report, Settings,
    agent::Removal,
    asked,
    clock::{self, Backoff, Moment, wait},
    error::words,
    node::{Node, platform},
    remote::Channel,
    server::{Server, Started},
    version::needed,
};

/// How many sessions of a tunnel are served at once. One more is closed.
const SERVING: usize = 256;

/// How many are closed at once, and how often each is tried.
const CLOSING: usize = 32;
const ATTEMPTS: u32 = 4;

/// The type of the sessions that are served.
const PORT: &str = "Port";

/// How many reports in a row fail before it is told, where the broker refuses none.
/// AWS can take a while to list a new node.
const LASTS: u32 = 3;

/// How many sessions a tunnel remembers, so that it takes up each once, if it can.
const REMEMBERED: usize = 1024;

/// What a caller is told of a session that is not served.
const NOT_SERVED: &str = "This tunnel does not take this session.";

/// What runs a tunnel.
pub(crate) struct Tunnel {
    name: TunnelName,
    /// Its full name, as the command line takes it.
    called: String,
    node: Node,
    server: Server,
    settings: Settings,
    report: Report,
    /// The services that it has now, once the device's list was looked at.
    services: watch::Receiver<Option<Services>>,
    state: Mutex<State>,
    /// Whether AWS has had a heartbeat.
    beaten: watch::Sender<bool>,
    /// The last report that its broker took in this run, by what it said and its date.
    taken: Mutex<Option<(Told, u64)>>,
    serving: Arc<Semaphore>,
    closing: Semaphore,
}

/// What a report tells of the tunnel: its services, and the encryption protocols it accepts.
type Told = (Services, Vec<Protocol>);

/// Whether the tunnel is online: both of these, which are `None` until it is known.
#[derive(Default)]
struct State {
    heartbeat: Option<Result<(), Error>>,
    channel: Option<Result<(), Error>>,
    reported: Option<Result<(), Error>>,
}

impl Tunnel {
    pub(crate) fn new(
        name: TunnelName,
        called: String,
        node: Node,
        server: Server,
        settings: Settings,
        report: Report,
        services: watch::Receiver<Option<Services>>,
    ) -> Tunnel {
        Tunnel {
            name,
            called,
            node,
            server,
            settings,
            report,
            services,
            state: Mutex::default(),
            beaten: watch::channel(false).0,
            taken: Mutex::default(),
            serving: Arc::new(Semaphore::new(SERVING)),
            closing: Semaphore::new(CLOSING),
        }
    }

    /// Runs it until `stop` says so, or its other end is gone. `removed` says why its
    /// registration is to go from this machine, once it is, and it runs on until it is
    /// stopped.
    pub(crate) async fn run(
        self: Arc<Tunnel>,
        mut stop: watch::Receiver<bool>,
        removed: watch::Sender<Option<Removal>>,
    ) {
        let mut sessions = Sessions::default();
        let beat = async {
            let removal = self.beat().await;
            removed.send_replace(Some(removal));
            std::future::pending().await
        };
        tokio::select! {
            () = beat => {}
            () = self.listen(&mut sessions, &mut stop) => {}
            () = self.tell() => {}
        }
    }

    /// Says from time to time that the device is there, until its broker says that the
    /// tunnel was removed, or AWS has refused its node as deregistered at every attempt for
    /// the time that the settings give, and says which.
    async fn beat(&self) -> Removal {
        let mut backoff = Backoff::new(self.settings.retry);
        let mut unknown = false;
        loop {
            let beat = self.node.heartbeat().await;
            let was_unknown = unknown;
            unknown = beat.is_err() && self.node.unknown();
            let time = match &beat {
                Ok(()) => {
                    backoff.reset();
                    self.beaten.send_replace(true);
                    self.settings.heartbeat
                }
                Err(error) if self.removed(error).await => return Removal::ThroughBroker,
                Err(error) => backoff.next(self.settings.longest(error)),
            };
            self.know(|state| state.heartbeat = Some(beat));
            if unknown && !was_unknown {
                self.say(Event::NodeUnknown {
                    called: self.called.clone(),
                    within: self.settings.deregistered,
                });
            }
            // Only for AWS's refusal of a deregistered node, which leaves the device no way to
            // ask its broker (`docs/research/2026-12-04-aws-session-behaviour.md`, fact 5).
            let unknown_for = self.node.unknown_for().filter(|_| unknown);
            if unknown_for.is_some_and(|time| time >= self.settings.deregistered) {
                return Removal::NodeUnknown;
            }
            // The attempt that removes it comes when the time is up, not at the end of a
            // backoff that may be longer than the time that is left.
            let time = match unknown_for {
                Some(unknown_for) => time.min(self.settings.deregistered - unknown_for),
                None => time,
            };
            for settled in self.node.settled() {
                self.say(settled);
            }
            // After the heartbeat, which it does not hold up.
            if let Some(change) = self.node.change_key().await {
                self.say(change);
            }
            wait(time).await;
        }
    }

    /// Whether its owner removed it through its broker, which is asked once AWS refuses its
    /// node. A broker that took a report of it in this run takes that report again while it
    /// has the tunnel.
    async fn removed(&self, error: &Error) -> bool {
        if !matches!(error, Error::Refused { .. }) {
            return false;
        }
        let taken = self
            .taken
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let Some((told, sent)) = taken else {
            return false;
        };
        let Ok(credentials) = self.node.credentials_for_broker().await else {
            return false;
        };
        let asked = self.node.report(&credentials, told, sent, Vec::new());
        let asked = asked.await;
        matches!(asked, Err(Error::Refused { kind, .. }) if kind == "not_your_tunnel")
    }

    /// Tells the broker what the tunnel has, and the encryption protocols that it accepts,
    /// once AWS knows its node, as the broker asks AWS about it, and then whenever that
    /// changes, or at least every `ask` of its settings, so that it learns of what the
    /// tunnel's owner asked of its services from elsewhere. It makes one report at a time,
    /// each dated after the one before it. Nothing the broker does ends it, or is taken
    /// over from it, but for what the device takes of what the owner asked.
    async fn tell(&self) {
        let mut beaten = self.beaten.subscribe();
        // Its other end is this tunnel's, and stays.
        let _ = beaten.wait_for(|beaten| *beaten).await;
        let mut services = self.services.clone();
        let mut encryption = self.server.encryption.clone();
        // What the broker last took of it, which is said once it is another.
        let mut known: Option<Encryption> = None;
        let mut backoff = Backoff::new(self.settings.retry);
        let mut failed = 0;
        let mut told = None;
        let mut lowest = None;
        let mut sent = None;
        // The broker's addresses as they were last kept.
        let mut addresses = None;
        // The device's answers to what the owner asked, which are in each report until the
        // broker hands those no more, and the list as the device's last answer left it.
        let mut answered: Vec<Answered> = Vec::new();
        let mut fresh = None;
        loop {
            // Who says what they are is gone, and the tunnel is about to stop.
            let current = services.wait_for(Option::is_some).await;
            let Ok(current) = current.map(|current| current.clone().unwrap_or_default()) else {
                return std::future::pending().await;
            };
            // What the device took is reported with its answer, before the next look.
            let current = fresh.take().unwrap_or(current);
            let required = *encryption.borrow_and_update();
            let report = (current, required.protocols());
            let reported = match self.node.credentials().await {
                Ok(credentials) => {
                    let date = TunnelReport::date(sent, now().get());
                    sent = Some(date);
                    let answers = answered.clone();
                    let reported = self
                        .node
                        .report(&credentials, report.clone(), date, answers);
                    let reported = reported.await;
                    if reported.is_ok() {
                        let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
                        *taken = Some((report, date));
                    }
                    if let Err(error) = &reported {
                        failed += 1;
                        let lasts = failed >= LASTS || matches!(error, Error::Refused { .. });
                        if lasts && told.as_ref() != Some(error) {
                            self.say(Event::NotReported(error.clone()));
                            told = Some(error.clone());
                        }
                    }
                    reported
                }
                // Its heartbeats tell of this.
                Err(error) => Err(error),
            };
            let changed = match reported {
                Ok(answer) => {
                    backoff.reset();
                    failed = 0;
                    if told.take().is_some() {
                        self.say(Event::Reported);
                    }
                    if known != Some(required) {
                        if known.is_some() || required == Encryption::Hybrid {
                            self.say(Event::Encryption(required));
                        }
                        known = Some(required);
                    }
                    if let Some(needed) = needed(&answer.lowest_agent_version)
                        && lowest.as_ref() != Some(&needed)
                    {
                        lowest = Some(needed.clone());
                        self.say(Event::UpdateNeeded { lowest: needed });
                    }
                    // A broker of an earlier release names none. Addresses are taken as
                    // the same answer again only once each of them is kept.
                    if !answer.addresses.is_empty()
                        && addresses.as_ref() != Some(&answer.addresses)
                        && let Ok(true) = self.node.keep_addresses(&answer.addresses).await
                    {
                        addresses = Some(answer.addresses);
                    }
                    if self.take(&answer.asked, &mut answered) {
                        fresh = self.server.list.read().ok();
                        continue;
                    }
                    tokio::select! {
                        changed = services.changed() => changed,
                        changed = encryption.changed() => changed,
                        () = wait(self.settings.ask) => Ok(()),
                    }
                }
                Err(error) => tokio::select! {
                    () = wait(backoff.next(self.settings.longest(&error))) => Ok(()),
                    // It may be what the broker refused.
                    changed = services.changed() => changed,
                    changed = encryption.changed() => changed,
                },
            };
            if changed.is_err() {
                return std::future::pending().await;
            }
        }
    }

    /// Answers what the tunnel's owner asked that its broker handed, and keeps the answers
    /// to what it still hands. Says whether there is any new answer to report.
    fn take(&self, asked: &[Asked], answered: &mut Vec<Answered>) -> bool {
        answered.retain(|it| asked.iter().any(|asked| asked.id == it.id));
        let mut new = false;
        for asked in asked {
            if answered.iter().any(|it| it.id == asked.id) {
                continue;
            }
            if let Some(answer) = asked::answer(&self.server.list, asked) {
                let id = asked.id.clone();
                answered.push(Answered { id, answer });
                new = true;
            }
        }
        new
    }

    /// Keeps the control channel open, until `stop` says so.
    async fn listen(self: &Arc<Tunnel>, sessions: &mut Sessions, stop: &mut watch::Receiver<bool>) {
        let mut backoff = Backoff::new(self.settings.retry);
        loop {
            let opened = tokio::select! {
                opened = self.open() => opened,
                () = stopped(stop) => return,
            };
            let error = match opened {
                Ok(socket) => {
                    let began = Moment::now();
                    self.know(|state| state.channel = Some(Ok(())));
                    let Some(error) = self.serve(socket, sessions, stop).await else {
                        return;
                    };
                    // One that is closed at once, each time, is no channel either.
                    if began.elapsed() > self.settings.longest(&error) {
                        backoff.reset();
                    }
                    error
                }
                Err(error) => error,
            };
            let time = backoff.next(self.settings.longest(&error));
            self.know(|state| state.channel = Some(Err(error)));
            tokio::select! {
                () = wait(time) => {}
                () = stopped(stop) => return,
            }
        }
    }

    async fn open(&self) -> Result<WebSocket, Error> {
        let instance_id = self.node.instance_id();
        let channel = Channel::Control { instance_id };
        // In this order: AWS has nowhere to send a session's start before.
        let mut socket = self.node.open(&channel).await?;
        let token = self.node.token(&channel).await?;
        let open = control::open(&token, AGENT_VERSION, platform(), &mut random);
        socket.send(open).await?;
        Ok(socket)
    }

    /// Serves a control channel until it is lost, and says why. `None` once `stop` says
    /// so.
    async fn serve(
        self: &Arc<Tunnel>,
        mut socket: WebSocket,
        sessions: &mut Sessions,
        stop: &mut watch::Receiver<bool>,
    ) -> Option<Error> {
        let mut heard = Moment::now();
        let mut pinged: Option<Moment> = None;
        loop {
            tokio::select! {
                () = stopped(stop) => {
                    socket.close().await;
                    return None;
                }
                incoming = socket.next() => {
                    heard = Moment::now();
                    pinged = None;
                    match incoming {
                        Incoming::Alive => {}
                        Incoming::Closed => {
                            let why = "the control channel closed";
                            return Some(Error::Unreachable(why.into()));
                        }
                        Incoming::Message(message) => match control::Event::read(message) {
                            Some(event) => {
                                if let Some(frame) = self.handle(event, sessions)
                                    && let Err(error) = socket.send(frame).await
                                {
                                    return Some(error.into());
                                }
                            }
                            None => self.say(Event::Ignored("an unreadable message".into())),
                        },
                    }
                }
                () = sleep(self.settings.patience / 2) => {}
            }
            match pinged {
                Some(pinged) if pinged.elapsed() >= self.settings.patience => {
                    let why = "the control channel is silent";
                    return Some(Error::Unreachable(why.into()));
                }
                None if heard.elapsed() >= self.settings.quiet => {
                    if let Err(error) = socket.ping().await {
                        return Some(error.into());
                    }
                    pinged = Some(Moment::now());
                }
                _ => {}
            }
        }
    }

    /// Acts on what AWS says, and gives what to answer.
    fn handle(self: &Arc<Tunnel>, event: control::Event, sessions: &mut Sessions) -> Option<Frame> {
        match event {
            control::Event::Started {
                session_id,
                session_type,
                properties,
            } => {
                // What is not acknowledged is said again. One that could not be taken up
                // is taken up then.
                sessions.forget_those_not_taken_up();
                if session_type == PORT {
                    return self.take_up(session_id, properties, sessions);
                }
                self.turn_away(session_id, &session_type, sessions)
            }
            control::Event::Closed { session_id } => {
                sessions.over(&session_id);
                None
            }
            control::Event::Other(kind) => {
                self.say(Event::Ignored(words(&kind)));
                None
            }
        }
    }

    /// Serves a session, whatever its caller is. Its channel is all that answers it.
    fn take_up(
        self: &Arc<Tunnel>,
        session_id: String,
        properties: BTreeMap<String, String>,
        sessions: &mut Sessions,
    ) -> Option<Frame> {
        match sessions.fate(&session_id) {
            Some(Fate::Served) => return None,
            Some(Fate::TurnedAway) => return self.turn_away(session_id, PORT, sessions),
            None => {}
        }
        if let Err(wrong) = clock::system() {
            self.say(Event::WrongClock(wrong.to_string()));
            return self.turn_away(session_id, PORT, sessions);
        }
        let Ok(permit) = self.serving.clone().try_acquire_owned() else {
            return self.turn_away(session_id, PORT, sessions);
        };
        sessions.remember(&session_id, Fate::Served);
        let over = sessions.until_over(&session_id);
        let tunnel = self.clone();
        sessions.running.spawn(async move {
            let _permit = permit;
            let started = Started {
                session_id: session_id.clone(),
                properties,
            };
            let open = |client_id: String| {
                let (tunnel, session_id) = (&tunnel, &session_id);
                async move { tunnel.channel(session_id, &client_id).await }
            };
            match tunnel.server.serve(started, open, over).await {
                Ok(()) => None,
                Err(error) => {
                    tunnel.say(Event::SessionNotOpened(error));
                    Some(session_id)
                }
            }
        });
        None
    }

    /// Opens a session's channel, with the token for it.
    async fn channel(
        &self,
        session_id: &str,
        client_id: &str,
    ) -> Result<(WebSocket, String), Error> {
        let channel = Channel::Data {
            session_id,
            client_id,
        };
        let token = self.node.token(&channel).await?;
        Ok((self.node.open(&channel).await?, token))
    }

    /// Closes a session that is not served, and gives what says so to AWS.
    fn turn_away(
        self: &Arc<Tunnel>,
        session_id: String,
        session_type: &str,
        sessions: &mut Sessions,
    ) -> Option<Frame> {
        let failed = control::failed(
            now(),
            self.node.instance_id(),
            &session_id,
            NOT_SERVED,
            &mut random,
        );
        if sessions.fate(&session_id).is_none() {
            sessions.remember(&session_id, Fate::TurnedAway);
            let tunnel = self.clone();
            let session_type = words(session_type);
            sessions.running.spawn(async move {
                match tunnel.close(&session_id).await {
                    Ok(()) => {
                        tunnel.say(Event::SessionClosed(session_type));
                        None
                    }
                    Err(error) => {
                        tunnel.say(Event::SessionNotClosed(error));
                        Some(session_id)
                    }
                }
            });
        }
        Some(failed)
    }

    /// Closes a session that is not served, so that its caller does not wait.
    async fn close(&self, session_id: &str) -> Result<(), Error> {
        let _permit = self.closing.acquire().await;
        let mut backoff = Backoff::new(self.settings.retry);
        let mut attempt = 1;
        loop {
            match self.refuse(session_id).await {
                Err(error) if attempt < ATTEMPTS => {
                    attempt += 1;
                    wait(backoff.next(self.settings.longest(&error))).await;
                }
                closed => return closed,
            }
        }
    }

    async fn refuse(&self, session_id: &str) -> Result<(), Error> {
        let refusal = Refusal::new(&mut random);
        let client_id = &refusal.client_id();
        let channel = Channel::Data {
            session_id,
            client_id,
        };
        let token = self.node.token(&channel).await?;
        let mut socket = self.node.open(&channel).await?;
        let instance_id = self.node.instance_id();
        let frames = refusal.frames(now(), instance_id, session_id, &token, &mut random);
        socket.send(frames.open).await?;
        socket.send(frames.connected).await?;
        sleep(self.settings.settle).await;
        socket.send(frames.terminating).await?;
        sleep(self.settings.settle).await;
        socket.close().await;
        Ok(())
    }

    /// Takes in what is known now, and reports what is new.
    fn know(&self, learn: impl FnOnce(&mut State)) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        learn(&mut state);
        let online = match (&state.heartbeat, &state.channel) {
            (Some(Err(error)), _) | (_, Some(Err(error))) => Err(error.clone()),
            (Some(Ok(())), Some(Ok(()))) => Ok(()),
            _ => return,
        };
        if state.reported.as_ref() == Some(&online) {
            return;
        }
        state.reported = Some(online.clone());
        self.say(match online {
            Ok(()) => Event::Online,
            Err(error) => Event::Offline(error),
        });
    }

    fn say(&self, event: Event) {
        (self.report)(self.name.as_str(), &event);
    }
}

/// A tunnel's sessions.
#[derive(Default)]
struct Sessions {
    known: VecDeque<(String, Fate)>,
    /// Each ends with the session, where that could not be served or closed.
    running: JoinSet<Option<String>>,
    /// What tells those that are served that AWS says they are over.
    served: HashMap<String, oneshot::Sender<()>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fate {
    Served,
    TurnedAway,
}

impl Sessions {
    fn forget_those_not_taken_up(&mut self) {
        while let Some(ended) = self.running.try_join_next() {
            if let Ok(Some(not_taken_up)) = ended {
                self.known.retain(|(known, _)| *known != not_taken_up);
            }
        }
    }

    /// AWS says that a session is over.
    fn over(&mut self, session_id: &str) {
        self.served.remove(session_id);
    }

    /// Waits until AWS says that a session is over, or as long as the tunnel runs.
    fn until_over(&mut self, session_id: &str) -> impl Future<Output = ()> + use<> {
        self.served.retain(|_, served| !served.is_closed());
        let (tell, told) = oneshot::channel();
        self.served.insert(session_id.to_owned(), tell);
        async {
            // What is not told is dropped.
            let _ = told.await;
        }
    }

    /// What became of a session, if it is known.
    fn fate(&self, session_id: &str) -> Option<Fate> {
        let known = self.known.iter().find(|(known, _)| known == session_id);
        known.map(|(_, fate)| *fate)
    }

    fn remember(&mut self, session_id: &str, fate: Fate) {
        if self.known.len() == REMEMBERED {
            self.known.pop_front();
        }
        self.known.push_back((session_id.to_owned(), fate));
    }
}

async fn stopped(stop: &mut watch::Receiver<bool>) {
    // An end that is gone says no more, which is a stop too.
    let _ = stop.wait_for(|stop| *stop).await;
}

#[cfg(test)]
mod tests {
    use zae_tunnel_core::WrongClock;

    use crate::{
        Event,
        clock::WRONG_CLOCK,
        devices::Device,
        replay::{Aws, Inner},
    };

    /// An agent whose system clock reads a time before the earliest one serves no
    /// session, since it would take a grant that has expired as one that holds: it
    /// closes one that AWS starts, as one it does not serve, and tells why (#250).
    #[tokio::test]
    async fn an_agent_whose_clock_reads_before_the_earliest_time_turns_a_session_away() {
        let aws = Aws::replay(&["register", "session", "report"]).await;
        let mut a_device = Device::new();
        a_device.register(&aws, "home").await;
        a_device.start(&aws);
        a_device
            .until(&aws, "home", |event| *event == Event::Online)
            .await;
        let wrong = WrongClock::new("the system clock", "-1000 ms since 1970");

        WRONG_CLOCK.set(Some(wrong.clone()));
        aws.start_session("a@example.com-1", "Port");

        let closed = Event::SessionClosed("Port".into());
        a_device.until(&aws, "home", |event| *event == closed).await;
        let ended = |state: &Inner| {
            let said = state.sessions.get("a@example.com-1");
            said.is_some_and(|said| said.last().is_some_and(|last| last == "Terminating"))
        };
        aws.until("it is closed", ended).await;
        a_device.stop().await;
        let told = a_device.events("home");
        let wrong_clock = Event::WrongClock(wrong.to_string());
        assert!(told.contains(&wrong_clock), "{told:?}");
        assert!(
            wrong_clock
                .to_string()
                .starts_with("a session is not served: the system clock reads -1000 ms since 1970"),
            "{wrong_clock}"
        );
        // It is not asked what it wants, as a session that is served is: it is closed.
        let said = &aws.state().sessions["a@example.com-1"];
        assert_eq!(*said, ["open", "Connected", "Terminating"]);
    }
}
