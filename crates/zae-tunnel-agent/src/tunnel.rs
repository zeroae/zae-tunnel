//! One tunnel, kept online.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, PoisonError},
    time::{SystemTime, UNIX_EPOCH},
};

use tokio::{
    sync::{Semaphore, watch},
    task::JoinSet,
    time::sleep,
};
use zae_tunnel_core::{
    UnixMillis, control,
    session::{Frame, Refusal},
};
use zae_tunnel_types::TunnelName;

use crate::{
    AGENT_VERSION, Error, Event, Report, Settings,
    clock::{Backoff, Moment, wait},
    error::words,
    node::{Node, platform},
    service::{Channel, Incoming, WebSocket},
};

/// How many sessions of a tunnel are closed at once, and how often each is tried.
const CLOSING: usize = 32;
const ATTEMPTS: u32 = 4;

/// How many sessions a tunnel remembers, so that it closes each once.
const REMEMBERED: usize = 256;

/// What a caller is told of a session that is not served.
const NOT_SERVED: &str = "This tunnel takes no sessions.";

/// What runs a tunnel.
pub(crate) struct Tunnel {
    name: TunnelName,
    node: Node,
    settings: Settings,
    report: Report,
    state: Mutex<State>,
    closing: Semaphore,
}

/// Whether the tunnel is online: both of these, which are `None` until it is known.
#[derive(Default)]
struct State {
    heartbeat: Option<Result<(), Error>>,
    channel: Option<Result<(), Error>>,
    reported: Option<Result<(), Error>>,
}

impl Tunnel {
    pub(crate) fn new(name: TunnelName, node: Node, settings: Settings, report: Report) -> Tunnel {
        Tunnel {
            name,
            node,
            settings,
            report,
            state: Mutex::default(),
            closing: Semaphore::new(CLOSING),
        }
    }

    /// Runs it until `stop` says so, or its other end is gone.
    pub(crate) async fn run(self: Arc<Tunnel>, mut stop: watch::Receiver<bool>) {
        let mut sessions = Sessions::default();
        tokio::select! {
            () = self.beat() => {}
            () = self.listen(&mut sessions, &mut stop) => {}
        }
    }

    /// Says from time to time that the box is there.
    async fn beat(&self) {
        let mut backoff = Backoff::new(self.settings.retry);
        let mut asked = false;
        loop {
            let beat = self.node.heartbeat().await;
            let time = match &beat {
                Ok(rotate) => {
                    if *rotate && !asked {
                        self.say(Event::KeyRotationAsked);
                    }
                    asked = *rotate;
                    backoff.reset();
                    self.settings.heartbeat
                }
                Err(error) => backoff.next(self.settings.longest(error)),
            };
            self.know(|state| state.heartbeat = Some(beat.map(drop)));
            wait(time).await;
        }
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
        // In this order: the service has nowhere to send a session's start before.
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
                                    return Some(error);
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
                        return Some(error);
                    }
                    pinged = Some(Moment::now());
                }
                _ => {}
            }
        }
    }

    /// Acts on what the service says, and gives what to answer.
    fn handle(self: &Arc<Tunnel>, event: control::Event, sessions: &mut Sessions) -> Option<Frame> {
        match event {
            control::Event::Started {
                session_id,
                session_type,
            } => {
                // What is not acknowledged is said again.
                if !sessions.remember(&session_id) {
                    return None;
                }
                let failed = control::failed(
                    now(),
                    self.node.instance_id(),
                    &session_id,
                    NOT_SERVED,
                    &mut random,
                );
                let tunnel = self.clone();
                sessions.closing.spawn(async move {
                    let closed = tunnel.close(&session_id).await;
                    tunnel.say(match closed {
                        Ok(()) => Event::SessionClosed(words(&session_type)),
                        Err(error) => Event::SessionNotClosed(error),
                    });
                });
                while sessions.closing.try_join_next().is_some() {}
                Some(failed)
            }
            control::Event::Closed { .. } => None,
            control::Event::Other(kind) => {
                self.say(Event::Ignored(words(&kind)));
                None
            }
        }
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
    known: VecDeque<String>,
    closing: JoinSet<()>,
}

impl Sessions {
    /// Whether the session is a new one.
    fn remember(&mut self, session_id: &str) -> bool {
        if self.known.iter().any(|known| known == session_id) {
            return false;
        }
        if self.known.len() == REMEMBERED {
            self.known.pop_front();
        }
        self.known.push_back(session_id.to_owned());
        true
    }
}

async fn stopped(stop: &mut watch::Receiver<bool>) {
    // An end that is gone says no more, which is a stop too.
    let _ = stop.wait_for(|stop| *stop).await;
}

fn random(bytes: &mut [u8]) {
    getrandom::fill(bytes).expect("the system has randomness");
}

fn now() -> UnixMillis {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let millis = since.unwrap_or_default().as_millis();
    let millis = u64::try_from(millis).unwrap_or_default();
    UnixMillis::new(millis.max(1)).expect("it is not zero")
}
