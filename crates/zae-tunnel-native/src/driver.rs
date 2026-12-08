//! The driver of a core (ADR 0004): what carries a session of it over a WebSocket, and
//! gives it the time and randomness. Both ends of a session have one.
//!
//! A [`Driver`] is what its caller keeps running, with [`Driver::next`]. A [`Link`] is
//! for those that open streams, and a [`Stream`] is one, which is read and written as a
//! connection is. Nobody but the core has a buffer: what it has no room for waits where
//! it comes from.

use std::{
    collections::{HashMap, VecDeque},
    fmt,
    future::poll_fn,
    io,
    num::NonZeroU64,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    task::{Context, Poll, Waker},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    sync::{Notify, oneshot},
    time::{Instant, sleep},
};
use zae_tunnel_core::{
    UnixMillis,
    grant::{PublicKey, Refusal},
    tunnel::{CallError, Error, Event, Input, Output, Read, Role, Settings, StreamId, Tunnel},
};

use crate::{Incoming, Turn, WebSocket};

/// The longest that a driver sleeps at once. A timer does not run while the machine
/// sleeps, so this is how late the core can have the time after it wakes.
pub(crate) const STEP: Duration = Duration::from_secs(5);

/// How long a session that nobody uses any more stays, at most, for the other end to
/// take what it was sent.
const LINGER: Duration = Duration::from_secs(10);

/// How long a client that ends its session waits, at most, for the agent to know.
const GOODBYE: Duration = Duration::from_secs(2);

/// The system clock, as a core takes it: refused where it reads a time before the
/// earliest that a clock that is right reads. A client starts no session, and an agent
/// serves none, with a clock that it refuses.
pub fn clock() -> Result<UnixMillis, WrongClock> {
    time(SystemTime::now())
}

/// The time, as a core takes it, once [`clock`] let its session start. Where the clock
/// reads wrong since, it is [`UnixMillis::EARLIEST`], which is a step backwards for that
/// core: no time passes, and its date stays where it was.
pub fn now() -> UnixMillis {
    clock().unwrap_or(UnixMillis::EARLIEST)
}

/// What the system clock read, as a core takes it.
fn time(read: SystemTime) -> Result<UnixMillis, WrongClock> {
    let millis = match read.duration_since(UNIX_EPOCH) {
        Ok(since) => i128::try_from(since.as_millis()).unwrap_or(i128::MAX),
        Err(before) => -i128::try_from(before.duration().as_millis()).unwrap_or(i128::MAX),
    };
    u64::try_from(millis)
        .ok()
        .and_then(UnixMillis::of_clock)
        .ok_or(WrongClock(millis))
}

/// The system clock reads a time before the earliest that a clock that is right reads:
/// what it read, in milliseconds since 1970, before it where it is negative.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WrongClock(i128);

impl fmt::Display for WrongClock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the system clock reads {} ms since 1970, before {} ms, 2026-12-01, the earliest \
             time that a clock that is right reads: set it right",
            self.0,
            UnixMillis::EARLIEST.get(),
        )
    }
}

impl std::error::Error for WrongClock {}

/// The system's randomness, as a core takes it.
pub fn random(bytes: &mut [u8]) {
    getrandom::fill(bytes).expect("the system has randomness");
}

/// A session's core, its driver, and a first link to it.
pub fn session(role: Role, settings: Settings) -> (Link, Driver) {
    of(Tunnel::new(role, settings, random))
}

/// The driver of a core, and a first link to it.
pub(crate) fn of(tunnel: Tunnel<fn(&mut [u8])>) -> (Link, Driver) {
    let shared = Arc::new(Shared {
        state: Mutex::new(State {
            tunnel,
            streams: HashMap::new(),
            granting: VecDeque::new(),
            users: 0,
            cut: false,
            closing: None,
            ended: None,
        }),
        wake: Notify::new(),
    });
    let driver = Driver {
        shared: shared.clone(),
        unused: None,
    };
    (Link::to(shared), driver)
}

/// What keeps a session going.
pub struct Driver {
    shared: Arc<Shared>,
    /// Since when nobody uses the session.
    unused: Option<Instant>,
}

/// What a driver's caller acts on.
#[derive(Debug)]
pub enum Happened {
    /// What the core says of the channel, or wants of the broker.
    Event(Event),
    /// A client opened a stream to this service.
    Opened { stream: Stream, service: String },
    /// The connection is lost, and another is wanted now. The WebSocket is of no more
    /// use.
    Reconnect,
    /// The session has ended, and so did its streams.
    Ended(Error),
    /// There is no link and no stream any more, and the other end has what it was sent.
    Unused,
}

impl Driver {
    /// The id that the channel is asked for with.
    pub fn client_id(&self) -> String {
        self.shared.state().tunnel.client_id()
    }

    /// For how long the other end has not been heard, as [`Tunnel::unheard`] says.
    pub fn unheard(&self) -> Duration {
        self.shared.state().tunnel.unheard(now())
    }

    /// Whether the other end has not been heard for so long that the session is taken to
    /// be gone, as [`Tunnel::is_away`] says.
    pub fn is_away(&self) -> bool {
        self.shared.state().tunnel.is_away(now())
    }

    /// Ends the session, in the client's role, as [`Link::close`] does.
    pub fn close(&self) {
        self.shared.close();
    }

    /// What its caller knows and the core is to know.
    pub fn handle(&self, input: Input<'_>) {
        let mut state = self.shared.state();
        state.cut &= !matches!(input, Input::Connected { .. });
        state.tunnel.handle(now(), input);
        drop(state);
        self.shared.wake.notify_one();
    }

    /// Carries the session, until there is something to act on. It may be dropped
    /// before, and called again. Without a WebSocket, what there is to send is lost,
    /// and the core sends it again.
    pub async fn next(&mut self, mut socket: Option<&mut WebSocket>) -> Happened {
        let shared = self.shared.clone();
        loop {
            // What it was is of no more use.
            socket = socket.filter(|_| !shared.state().cut);
            let mut lost = false;
            let woken = shared.wake.notified();
            let until = match self.take(socket.as_deref_mut()) {
                Ok(until) => until,
                Err(happened) => return happened,
            };
            tokio::select! {
                () = woken => {}
                () = sleep(until.min(STEP)) => {}
                turn = turn(socket.as_deref_mut()) => match turn {
                    Turn::Incoming(Incoming::Message(message)) => {
                        shared.state().tunnel.handle(now(), Input::Message(message));
                    }
                    Turn::Incoming(Incoming::Closed) => lost = true,
                    Turn::Incoming(Incoming::Alive) | Turn::Sent => {}
                }
            }
            if lost || socket.as_deref().is_some_and(WebSocket::is_stuck) {
                let mut state = shared.state();
                state.cut = true;
                state.tunnel.handle(now(), Input::Disconnected);
            }
        }
    }

    /// Takes what comes out of the core, and says when to come back for more.
    fn take(&mut self, mut socket: Option<&mut WebSocket>) -> Result<Duration, Happened> {
        let shared = &self.shared;
        let mut state = shared.state();
        let now = now();
        let mut until = STEP;
        while socket.as_deref().is_none_or(WebSocket::has_room) {
            match state.tunnel.poll(now) {
                Output::Send(frame) => {
                    if let Some(socket) = &mut socket {
                        socket.put(frame);
                    }
                }
                Output::Event(event) => {
                    if let Some(happened) = state.happened(event) {
                        // A new stream's lock is the one that is held here.
                        drop(state);
                        return Err(happened.into_happened(shared));
                    }
                }
                Output::Wait(at) => {
                    let wait = at.map(|at| at.get().saturating_sub(now.get()));
                    until = wait.map_or(STEP, Duration::from_millis);
                    break;
                }
            }
        }
        if let Some(since) = state.closing {
            let Some(left) = GOODBYE.checked_sub(since.elapsed()) else {
                return Err(Happened::Ended(Error::Closed));
            };
            return Ok(until.min(left));
        }
        if state.users > 0 {
            self.unused = None;
            return Ok(until);
        }
        let since = *self.unused.get_or_insert_with(Instant::now);
        match LINGER.checked_sub(since.elapsed()) {
            Some(left) if !state.tunnel.is_delivered() => Ok(until.min(left)),
            _ => Err(Happened::Unused),
        }
    }
}

async fn turn(socket: Option<&mut WebSocket>) -> Turn {
    match socket {
        Some(socket) => socket.turn().await,
        None => std::future::pending().await,
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        let mut state = self.shared.state();
        state.end("nothing carries it any more");
    }
}

/// What opens streams of a session. The session lasts while there is one, or a stream.
pub struct Link {
    shared: Arc<Shared>,
}

impl Link {
    fn to(shared: Arc<Shared>) -> Link {
        shared.state().users += 1;
        Link { shared }
    }

    /// The key that the core made for the session, in the client's role.
    pub fn client_key(&self) -> Option<PublicKey> {
        self.shared.state().tunnel.client_key()
    }

    /// Opens a stream to a service, as [`Tunnel::open`] does.
    pub fn open(&self, service: &str) -> Result<Stream, CallError> {
        let id = self.shared.state().tunnel.open(now(), service)?;
        self.shared.wake.notify_one();
        Ok(Stream::new(self.shared.clone(), id))
    }

    /// Ends the session at once, in the client's role, with all that its streams hold.
    /// Its driver has [`Happened::Ended`] once the agent knows, or soon where it does not.
    pub fn close(&self) {
        self.shared.close();
    }

    /// The session's rate cap from now on, as [`Input::RateCap`] has it.
    pub fn rate_cap(&self, cap: Option<NonZeroU64>) {
        let mut state = self.shared.state();
        state.tunnel.handle(now(), Input::RateCap(cap));
        self.shared.wake.notify_one();
    }

    /// Whether the session has ended, or nothing carries it any more.
    pub fn is_over(&self) -> bool {
        self.shared.state().ended.is_some()
    }

    /// Whether the agent holds a grant for a service, as [`Tunnel::holds_grant`] says.
    pub fn holds_grant(&self, service: &str) -> bool {
        self.shared.state().tunnel.holds_grant(now(), service)
    }

    /// Sends the agent a further grant, as [`Tunnel::further_grant`] does, and waits for
    /// its answer. Dropped, it is sent all the same.
    pub async fn further_grant(&self, grant: &str) -> Result<(), GrantError> {
        let answer = {
            let mut state = self.shared.state();
            if let Some(why) = &state.ended {
                return Err(GrantError::Lost(why.clone()));
            }
            let sent = state.tunnel.further_grant(now(), grant);
            sent.map_err(GrantError::NotSent)?;
            let (tell, answer) = oneshot::channel();
            state.granting.push_back(tell);
            answer
        };
        self.shared.wake.notify_one();
        match answer.await {
            Ok(answer) => answer.map_err(GrantError::Refused),
            Err(_) => {
                let why = self.shared.state().ended.clone();
                Err(GrantError::Lost(why.unwrap_or_default()))
            }
        }
    }
}

impl Clone for Link {
    fn clone(&self) -> Link {
        Link::to(self.shared.clone())
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.shared.state().users -= 1;
        self.shared.wake.notify_one();
    }
}

/// Why a stream is over, or the session of it. It is inside an [`io::Error`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamError {
    /// The agent refused it.
    Refused(Refusal),
    /// The other end reset it.
    Reset,
    /// The session is gone, and why.
    Lost(String),
}

impl StreamError {
    /// The one that is inside an error of a stream's.
    pub fn of(error: &io::Error) -> Option<&StreamError> {
        error.get_ref()?.downcast_ref()
    }
}

/// Why the agent did not take a further grant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GrantError {
    /// It was not sent.
    NotSent(CallError),
    /// The agent refused it.
    Refused(Refusal),
    /// The session is gone, and why.
    Lost(String),
}

/// A stream of a session.
#[derive(Debug)]
pub struct Stream {
    shared: Arc<Shared>,
    id: StreamId,
}

impl Stream {
    fn new(shared: Arc<Shared>, id: StreamId) -> Stream {
        let mut state = shared.state();
        state.users += 1;
        let ended = state.ended.clone();
        let slot = state.streams.entry(id).or_default();
        slot.held = true;
        slot.over = slot.over.take().or(ended.map(StreamError::Lost));
        drop(state);
        Stream { shared, id }
    }

    /// Ends it at once at both ends, with what it holds. One that is over stays as it is.
    pub fn reset(&self) {
        let mut state = self.shared.state();
        let state = &mut *state;
        state.tunnel.reset(now(), self.id);
        if let Some(slot) = state.streams.get_mut(&self.id) {
            slot.over.get_or_insert(StreamError::Reset);
            slot.wake();
        }
        self.shared.wake.notify_one();
    }

    /// Refuses it, in the agent's role, as [`Tunnel::refuse`] does.
    pub fn refuse(&self, reason: Refusal) {
        // One that is over is refused to nobody.
        let _ = self.shared.state().tunnel.refuse(now(), self.id, reason);
        self.shared.wake.notify_one();
    }

    /// Waits until it is broken, which one that came to its end never is.
    pub async fn broken(&self) -> StreamError {
        poll_fn(|context| {
            let mut state = self.shared.state();
            let slot = state.streams.entry(self.id).or_default();
            slot.watcher = Some(context.waker().clone());
            slot.over.clone().map_or(Poll::Pending, Poll::Ready)
        })
        .await
    }

    fn poll_read_some(
        &self,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let mut state = self.shared.state();
        let State {
            tunnel, streams, ..
        } = &mut *state;
        let slot = streams.entry(self.id).or_default();
        if slot.read_all || buffer.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        // What came in before the session ended can still be read.
        if let Some(error @ (StreamError::Refused(_) | StreamError::Reset)) = &slot.over {
            return Poll::Ready(Err(error.clone().into()));
        }
        match tunnel.read(now(), self.id, buffer.initialize_unfilled()) {
            Ok(Read::Bytes(count)) => {
                buffer.advance(count);
                // The other end may have more room now.
                self.shared.wake.notify_one();
                Poll::Ready(Ok(()))
            }
            Ok(Read::Ended) => {
                slot.read_all = true;
                Poll::Ready(Ok(()))
            }
            Ok(Read::Waiting) if slot.over.is_none() => {
                slot.reader = Some(context.waker().clone());
                Poll::Pending
            }
            Ok(Read::Waiting) | Err(_) => Poll::Ready(Err(slot.error())),
        }
    }

    fn poll_write_some(&self, context: &mut Context<'_>, bytes: &[u8]) -> Poll<io::Result<usize>> {
        let mut state = self.shared.state();
        let State {
            tunnel, streams, ..
        } = &mut *state;
        let slot = streams.entry(self.id).or_default();
        if let Some(error) = &slot.over {
            return Poll::Ready(Err(error.clone().into()));
        }
        if bytes.is_empty() {
            return Poll::Ready(Ok(0));
        }
        match tunnel.write(now(), self.id, bytes) {
            Ok(0) => {
                slot.writer = Some(context.waker().clone());
                Poll::Pending
            }
            Ok(count) => {
                self.shared.wake.notify_one();
                Poll::Ready(Ok(count))
            }
            Err(CallError::Finished | CallError::NoStream) => {
                Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()))
            }
            Err(_) => Poll::Ready(Err(slot.error())),
        }
    }

    fn finish(&self) -> io::Result<()> {
        let mut state = self.shared.state();
        let State {
            tunnel, streams, ..
        } = &mut *state;
        let slot = streams.entry(self.id).or_default();
        if let Some(error) = &slot.over {
            return Err(error.clone().into());
        }
        self.shared.wake.notify_one();
        match tunnel.finish(now(), self.id) {
            Ok(()) | Err(CallError::Finished | CallError::NoStream) => Ok(()),
            Err(_) => Err(slot.error()),
        }
    }
}

impl Drop for Stream {
    /// What was written goes out, and the other end is told that there is no more. What
    /// comes in from here on is for nobody, which resets the stream.
    fn drop(&mut self) {
        let _ = self.finish();
        let mut state = self.shared.state();
        state.users -= 1;
        if let Some(slot) = state.streams.get_mut(&self.id) {
            slot.held = false;
        }
        state.discard(self.id);
        self.shared.wake.notify_one();
    }
}

impl AsyncRead for Stream {
    fn poll_read(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.poll_read_some(context, buffer)
    }
}

impl AsyncWrite for Stream {
    fn poll_write(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.poll_write_some(context, bytes)
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        // The driver sends what there is, as soon as it can.
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(self.finish())
    }
}

/// Its two ways can be used at once.
impl AsyncRead for &Stream {
    fn poll_read(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.poll_read_some(context, buffer)
    }
}

impl AsyncWrite for &Stream {
    fn poll_write(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.poll_write_some(context, bytes)
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(self.finish())
    }
}

/// What a driver, its links and its streams share.
struct Shared {
    state: Mutex<State>,
    /// Wakes the driver.
    wake: Notify,
}

struct State {
    tunnel: Tunnel<fn(&mut [u8])>,
    streams: HashMap<StreamId, Slot>,
    /// Who waits for the agent's answers to further grants, which come in their order.
    granting: VecDeque<oneshot::Sender<Result<(), Refusal>>>,
    /// How many links and streams there are.
    users: usize,
    /// The connection was lost, and there is no other.
    cut: bool,
    /// Since when this end ends the session.
    closing: Option<Instant>,
    /// Why the session ended.
    ended: Option<String>,
}

/// What is known of a stream that the core does not say again.
#[derive(Default)]
struct Slot {
    /// There is a [`Stream`] of it.
    held: bool,
    reader: Option<Waker>,
    writer: Option<Waker>,
    watcher: Option<Waker>,
    /// All of it was read.
    read_all: bool,
    over: Option<StreamError>,
}

impl Slot {
    fn wake(&mut self) {
        let wakers = [&mut self.reader, &mut self.writer, &mut self.watcher];
        for waker in wakers.into_iter().filter_map(Option::take) {
            waker.wake();
        }
    }

    fn error(&self) -> io::Error {
        self.over.clone().unwrap_or(StreamError::Reset).into()
    }
}

/// What is to become a [`Happened`] once the state is let go.
enum Next {
    Happened(Happened),
    Opened(StreamId, String),
}

impl Next {
    fn into_happened(self, shared: &Arc<Shared>) -> Happened {
        match self {
            Next::Happened(happened) => happened,
            Next::Opened(id, service) => Happened::Opened {
                stream: Stream::new(shared.clone(), id),
                service,
            },
        }
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn close(&self) {
        let mut state = self.state();
        if state.closing.is_none() {
            state.closing = Some(Instant::now());
            state.tunnel.close(now());
            state.end("this end closed it");
            self.wake.notify_one();
        }
    }
}

impl State {
    /// Takes an event, and gives what the driver's caller is to know.
    fn happened(&mut self, event: Event) -> Option<Next> {
        let (stream, over) = match event {
            Event::Opened { stream, service } => return Some(Next::Opened(stream, service)),
            Event::Reconnect => return Some(Next::Happened(Happened::Reconnect)),
            Event::Ended(error) => {
                self.end(&error.to_string());
                return Some(Next::Happened(Happened::Ended(error)));
            }
            Event::Granted { .. } => return self.answered(Ok(())),
            Event::GrantRefused { reason, .. } => return self.answered(Err(reason)),
            Event::Open { .. } | Event::GrantKeysNeeded | Event::GrantNeeded { .. } => {
                return Some(Next::Happened(Happened::Event(event)));
            }
            Event::Readable(stream) | Event::Writable(stream) => (stream, None),
            Event::Reset(stream) => (stream, Some(StreamError::Reset)),
            Event::Refused { stream, reason } => (stream, Some(StreamError::Refused(reason))),
            Event::SessionLost { stream, error } => {
                (stream, Some(StreamError::Lost(error.to_string())))
            }
        };
        if let Some(slot) = self.streams.get_mut(&stream) {
            // What it was over for first is why, as the end that closed the session says.
            if slot.over.is_none() {
                slot.over = over;
            }
            slot.wake();
        }
        self.discard(stream);
        None
    }

    /// Tells who waits for it of the agent's answer to a further grant.
    fn answered(&mut self, answer: Result<(), Refusal>) -> Option<Next> {
        if let Some(waits) = self.granting.pop_front() {
            // Whoever it was may have gone.
            let _ = waits.send(answer);
        }
        None
    }

    /// Lets go of a stream that nobody holds, as far as it is done.
    fn discard(&mut self, id: StreamId) {
        let Some(slot) = self.streams.get(&id).filter(|slot| !slot.held) else {
            return;
        };
        let mut byte = [0];
        let done = match self.tunnel.read(now(), id, &mut byte) {
            _ if slot.over.is_some() || slot.read_all => true,
            Ok(Read::Waiting) => false,
            Ok(Read::Bytes(_)) => {
                self.tunnel.reset(now(), id);
                true
            }
            Ok(Read::Ended) | Err(_) => true,
        };
        if done {
            self.streams.remove(&id);
        }
    }

    fn end(&mut self, why: &str) {
        self.ended.get_or_insert(why.to_owned());
        self.granting.clear();
        for slot in self.streams.values_mut() {
            slot.over
                .get_or_insert_with(|| StreamError::Lost(why.to_owned()));
            slot.wake();
        }
        self.streams.retain(|_, slot| slot.held);
    }
}

impl fmt::Debug for Shared {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Shared")
    }
}

impl fmt::Display for StreamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StreamError::Refused(reason) => write!(f, "refused: {reason}"),
            StreamError::Reset => f.write_str("the other end reset the stream"),
            StreamError::Lost(why) => write!(f, "the session is over: {why}"),
        }
    }
}

impl std::error::Error for StreamError {}

impl From<StreamError> for io::Error {
    fn from(error: StreamError) -> io::Error {
        let kind = match error {
            StreamError::Refused(_) => io::ErrorKind::ConnectionRefused,
            StreamError::Reset => io::ErrorKind::ConnectionReset,
            StreamError::Lost(_) => io::ErrorKind::ConnectionAborted,
        };
        io::Error::new(kind, error)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::BTreeSet,
        time::{Duration, SystemTime, UNIX_EPOCH},
    };

    use zae_tunnel_core::{
        UnixMillis,
        tunnel::{Role, Settings},
    };

    use super::{now, session, time};

    fn system_millis() -> u64 {
        let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        u64::try_from(since.as_millis()).unwrap()
    }

    /// The driver gives each core the system's randomness itself, and its caller gives
    /// none (ADR 0004, decision 3): each session's key is its own.
    #[test]
    fn each_session_that_the_driver_makes_has_a_key_of_its_own() {
        let keys: BTreeSet<_> = (0..16)
            .map(|_| {
                let role = Role::Client {
                    version: "1.2.896.0".into(),
                };
                let (link, _driver) = session(role, Settings::default());
                link.client_key().expect("a client's core makes a key").0
            })
            .collect();
        assert_eq!(keys.len(), 16);
    }

    /// The driver gives each core the system's time, which is no time of zero.
    #[test]
    fn the_time_that_the_driver_gives_a_core_is_the_systems() {
        let before = system_millis();
        let given = now().get();
        let after = system_millis();
        assert!(
            (before..=after).contains(&given),
            "{before} <= {given} <= {after}"
        );
    }

    /// A system clock that reads 1970, a time before it, or one before the earliest that
    /// a clock that is right reads, is refused, with an error that names it, rather than
    /// given to a core (#243).
    #[test]
    fn a_system_clock_that_reads_before_the_earliest_time_is_refused_by_name() {
        let earliest = UNIX_EPOCH + Duration::from_millis(UnixMillis::EARLIEST.get());
        let wrong = [
            UNIX_EPOCH,
            UNIX_EPOCH - Duration::from_secs(1),
            earliest - Duration::from_millis(1),
        ];
        for wrong in wrong {
            let error = time(wrong).expect_err("it is wrong");
            assert!(
                error.to_string().starts_with("the system clock reads "),
                "{error}"
            );
        }
        assert_eq!(time(earliest), Ok(UnixMillis::EARLIEST));
    }
}
