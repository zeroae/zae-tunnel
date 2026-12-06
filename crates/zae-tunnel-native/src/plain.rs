//! The driver of an agent's session whose client may speak no tunnel layer: see
//! [`zae_tunnel_core::arrival`] and [`zae_tunnel_core::session::plain`].
//!
//! An [`Arriving`] is such a session before it is known what its client speaks. It becomes
//! a [`Driver`], which gives a [`Stream`] for each connection of an app's, or a tunnel's
//! [`driver::Driver`](crate::driver::Driver).

use std::{
    collections::{HashMap, VecDeque},
    fmt, io,
    pin::{Pin, pin},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    task::{Context, Poll, Waker},
    time::Duration,
};

use bytes::{Buf, Bytes};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::TcpStream,
    sync::Notify,
    time::{sleep, timeout},
};
use zae_tunnel_core::{
    UnixMillis,
    arrival::{self, Arrival},
    session::{
        self,
        plain::{Error, Event, Input, Output, PlainSession, StreamId},
    },
    tunnel,
};

use crate::{
    Frame, Incoming, Reconnects, Turn, WebSocket,
    carry::{Local, copy},
    driver::{self, Link, STEP, now, random},
};

/// How long an app has to say all of what it says once the client has closed its
/// connection, which is for nobody.
const CLOSING: Duration = Duration::from_secs(10);

type Random = fn(&mut [u8]);

/// What a core puts out.
enum Out<T> {
    Send(Frame),
    Happened(T),
    Wait(Option<UnixMillis>),
}

/// A core, as a WebSocket carries it.
trait Carried {
    type Happened;

    fn poll(&mut self, now: UnixMillis) -> Out<Self::Happened>;
    fn message(&mut self, message: Bytes);
    fn disconnected(&mut self);
}

/// Carries a session until there is something to act on, over the WebSocket there is, or
/// with none while another is asked for. It may be dropped before, and called again.
async fn next<C: Carried>(
    core: &mut C,
    wake: &Notify,
    mut socket: Option<&mut WebSocket>,
) -> C::Happened {
    let mut connected = socket.is_some();
    loop {
        let woken = wake.notified();
        let now = now();
        let mut until = STEP;
        while !connected || socket.as_deref().is_none_or(WebSocket::has_room) {
            match core.poll(now) {
                Out::Send(frame) if connected => {
                    if let Some(socket) = socket.as_deref_mut() {
                        socket.put(frame);
                    }
                }
                Out::Send(_) => {}
                Out::Happened(happened) => return happened,
                Out::Wait(at) => {
                    let wait = at.map(|at| at.get().saturating_sub(now.get()));
                    until = wait.map_or(STEP, Duration::from_millis);
                    break;
                }
            }
        }
        let mut lost = false;
        tokio::select! {
            () = woken => {}
            () = sleep(until.min(STEP)) => {}
            turn = turn(socket.as_deref_mut()), if connected => match turn {
                Turn::Incoming(Incoming::Message(message)) => core.message(message),
                Turn::Incoming(Incoming::Closed) => lost = true,
                Turn::Incoming(Incoming::Alive) | Turn::Sent => {}
            }
        }
        if connected && (lost || socket.as_deref().is_some_and(WebSocket::is_stuck)) {
            core.disconnected();
            connected = false;
        }
    }
}

async fn turn(socket: Option<&mut WebSocket>) -> Turn {
    match socket {
        Some(socket) => socket.turn().await,
        None => std::future::pending().await,
    }
}

/// A session whose client has not said what it speaks.
pub struct Arriving(Arrival<Random>);

impl Arriving {
    /// The settings are the ones of a plain session.
    pub fn new(role: session::Role, settings: session::Settings) -> Arriving {
        Arriving(Arrival::new(role, settings, random))
    }

    /// The id that the channel is asked for with.
    pub fn client_id(&self) -> String {
        self.0.client_id()
    }

    /// What its caller knows and the core is to know.
    pub fn handle(&mut self, input: arrival::Input<'_>) {
        self.0.handle(now(), input);
    }

    /// For how long the client has not been heard, over whatever connections there were
    /// meanwhile.
    pub fn unheard(&mut self) -> Duration {
        self.0.unheard(now())
    }

    /// Carries the session, until there is something to act on, over the WebSocket there
    /// is, or with none while another is asked for. It may be dropped before, and called
    /// again.
    pub async fn next(&mut self, socket: Option<&mut WebSocket>) -> arrival::Event {
        next(&mut self.0, &Notify::new(), socket).await
    }

    /// Goes on with no tunnel layer.
    pub fn into_plain(self) -> Driver {
        Driver::of(self.0.into_plain())
    }

    /// Goes on with the tunnel layer, which refuses a client that speaks none.
    pub fn into_tunnel(
        self,
        role: tunnel::Role,
        settings: tunnel::Settings,
    ) -> (Link, driver::Driver) {
        driver::of(self.0.into_tunnel(now(), role, settings))
    }
}

impl Carried for Arrival<Random> {
    type Happened = arrival::Event;

    fn poll(&mut self, now: UnixMillis) -> Out<arrival::Event> {
        match Arrival::poll(self, now) {
            arrival::Output::Send(frame) => Out::Send(frame),
            arrival::Output::Event(event) => Out::Happened(event),
            arrival::Output::Wait(until) => Out::Wait(until),
        }
    }

    fn message(&mut self, message: Bytes) {
        self.handle(now(), arrival::Input::Message(message));
    }

    fn disconnected(&mut self) {
        self.handle(now(), arrival::Input::Disconnected);
    }
}

/// What keeps a plain session going.
pub struct Driver(Arc<Shared>);

/// What a driver's caller acts on.
#[derive(Debug)]
pub enum Happened {
    /// The handshake is complete, and a client may open streams. It comes once, and
    /// first.
    Open,
    /// The client opened a stream.
    Opened(Stream),
    /// The connection is lost, and another is wanted now.
    Reconnect,
    /// The session has ended, and so did its streams.
    Ended(Error),
}

impl Driver {
    /// A client's session with no tunnel layer, as AWS's own client opens one, which
    /// reports this version in AWS's numbering. The settings are the ones of a plain
    /// session. Its caller connects it with the token of the session's start.
    pub fn client(version: String, settings: session::Settings) -> Driver {
        let role = session::Role::Client { version };
        Driver::of(PlainSession::new(role, settings, random))
    }

    fn of(session: PlainSession<Random>) -> Driver {
        let state = State {
            session,
            open: HashMap::new(),
            slots: HashMap::new(),
            next: 0,
            ended: false,
        };
        Driver(Arc::new(Shared {
            state: Mutex::new(state),
            wake: Notify::new(),
        }))
    }

    /// A client's new stream, which can be written to at once. `None` for an agent's,
    /// before [`Happened::Open`], once the session is over, and while no more streams
    /// may be open.
    pub fn open(&self) -> Option<Stream> {
        let mut state = self.0.state();
        let stream = state.session.open(now())?;
        let slot = state.slot_for(stream);
        drop(state);
        self.0.wake.notify_one();
        Some(Stream {
            shared: self.0.clone(),
            slot,
        })
    }

    /// What its caller knows and the core is to know.
    pub fn handle(&self, input: Input<'_>) {
        self.0.state().session.handle(now(), input);
        self.0.wake.notify_one();
    }

    /// For how long the other end has not been heard, over whatever connections there
    /// were meanwhile.
    pub fn unheard(&self) -> Duration {
        self.0.state().session.unheard(now())
    }

    /// The id that the channels are asked for with.
    pub fn client_id(&self) -> String {
        self.0.state().session.client_id()
    }

    /// Carries the session, until there is something to act on, over the WebSocket there
    /// is, or with none while another is asked for. It may be dropped before, and called
    /// again.
    pub async fn next(&mut self, socket: Option<&mut WebSocket>) -> Happened {
        let shared = self.0.clone();
        next(&mut &*shared, &shared.wake, socket)
            .await
            .into_happened(&shared)
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        self.0.state().end();
    }
}

/// Its caller knows how long a client may be away.
impl Reconnects for Driver {
    type Happened = Happened;

    fn carry<'a>(
        &'a mut self,
        socket: Option<&'a mut WebSocket>,
    ) -> impl Future<Output = Happened> + Send + 'a {
        self.next(socket)
    }

    fn wants_another(happened: &Happened) -> bool {
        matches!(happened, Happened::Reconnect)
    }

    fn is_away(&mut self) -> bool {
        false
    }

    fn connected(&mut self, token: &str) {
        self.handle(Input::Connected { token });
    }

    fn disconnected(&mut self) {
        self.handle(Input::Disconnected);
    }

    fn lost(&mut self) {
        self.handle(Input::Lost);
    }
}

/// Its caller knows how long a client may be away.
impl Reconnects for Arriving {
    type Happened = arrival::Event;

    fn carry<'a>(
        &'a mut self,
        socket: Option<&'a mut WebSocket>,
    ) -> impl Future<Output = arrival::Event> + Send + 'a {
        self.next(socket)
    }

    fn wants_another(happened: &arrival::Event) -> bool {
        matches!(happened, arrival::Event::Reconnect)
    }

    fn is_away(&mut self) -> bool {
        false
    }

    fn connected(&mut self, token: &str) {
        self.handle(arrival::Input::Connected { token });
    }

    fn disconnected(&mut self) {
        self.handle(arrival::Input::Disconnected);
    }

    fn lost(&mut self) {
        self.handle(arrival::Input::Lost);
    }
}

/// What is to become a [`Happened`] once the state is let go.
enum Next {
    Happened(Happened),
    Opened(u64),
}

impl Next {
    fn into_happened(self, shared: &Arc<Shared>) -> Happened {
        match self {
            Next::Happened(happened) => happened,
            Next::Opened(slot) => Happened::Opened(Stream {
                shared: shared.clone(),
                slot,
            }),
        }
    }
}

/// What a driver and its streams share.
struct Shared {
    state: Mutex<State>,
    /// Wakes the driver.
    wake: Notify,
}

struct State {
    session: PlainSession<Random>,
    /// The slot of each stream that is open. A client may use the id of one that is over
    /// for another.
    open: HashMap<StreamId, u64>,
    /// One for each [`Stream`].
    slots: HashMap<u64, Slot>,
    next: u64,
    ended: bool,
}

#[derive(Default)]
struct Slot {
    /// `None` once the stream is over at both ends.
    id: Option<StreamId>,
    /// It was over because the session was.
    lost: bool,
    /// What came in and was not read. While there is any, no more is let in.
    incoming: VecDeque<Bytes>,
    reader: Option<Waker>,
    writer: Option<Waker>,
}

impl Slot {
    fn wake(&mut self) {
        let wakers = [&mut self.reader, &mut self.writer];
        for waker in wakers.into_iter().filter_map(Option::take) {
            waker.wake();
        }
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Carried for &Shared {
    type Happened = Next;

    fn poll(&mut self, now: UnixMillis) -> Out<Next> {
        let mut state = self.state();
        loop {
            match state.session.poll(now) {
                Output::Send(frame) => return Out::Send(frame),
                Output::Wait(until) => return Out::Wait(until),
                Output::Event(event) => {
                    if let Some(next) = state.take(now, event) {
                        return Out::Happened(next);
                    }
                }
            }
        }
    }

    fn message(&mut self, message: Bytes) {
        self.state().session.handle(now(), Input::Message(message));
    }

    fn disconnected(&mut self) {
        self.state().session.handle(now(), Input::Disconnected);
    }
}

impl State {
    /// Takes an event, and gives what the driver's caller is to know.
    fn take(&mut self, now: UnixMillis, event: Event) -> Option<Next> {
        match event {
            Event::Opened(stream) => return Some(Next::Opened(self.slot_for(stream))),
            Event::Bytes { stream, bytes } => {
                if let Some(slot) = self.slot(stream) {
                    slot.incoming.push_back(bytes);
                    slot.wake();
                }
                let reading = false;
                self.session.handle(now, Input::Reading { stream, reading });
            }
            Event::Writable(stream) => {
                if let Some(slot) = self.slot(stream) {
                    slot.wake();
                }
            }
            Event::Closed(stream) => {
                if let Some(slot) = self.slot(stream) {
                    slot.id = None;
                    slot.wake();
                }
                self.open.remove(&stream);
            }
            Event::Reconnect => return Some(Next::Happened(Happened::Reconnect)),
            Event::Ended(error) => {
                self.end();
                return Some(Next::Happened(Happened::Ended(error)));
            }
            Event::Open { .. } => return Some(Next::Happened(Happened::Open)),
        }
        None
    }

    /// The slot of a stream that is new.
    fn slot_for(&mut self, stream: StreamId) -> u64 {
        let key = self.next;
        self.next += 1;
        self.open.insert(stream, key);
        let slot = Slot {
            id: Some(stream),
            ..Slot::default()
        };
        self.slots.insert(key, slot);
        key
    }

    fn slot(&mut self, stream: StreamId) -> Option<&mut Slot> {
        self.slots.get_mut(self.open.get(&stream)?)
    }

    /// Closes a stream, unless it is over.
    fn close(&mut self, key: u64) {
        let slot = self.slots.get_mut(&key);
        if let Some(stream) = slot.and_then(|slot| slot.id.take()) {
            self.open.remove(&stream);
            self.session.handle(now(), Input::Close(stream));
        }
    }

    fn end(&mut self) {
        self.ended = true;
        self.open.clear();
        for slot in self.slots.values_mut() {
            slot.lost |= slot.id.take().is_some();
            slot.wake();
        }
    }
}

/// A stream of a plain session, which is read and written as a connection is.
///
/// It has no end of one way alone: to shut it down closes it, with what did not come in,
/// and one that the client closed has come to its end. What is written to one that is
/// closed is for nobody.
pub struct Stream {
    shared: Arc<Shared>,
    slot: u64,
}

impl Stream {
    fn poll_read_some(
        &self,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let mut state = self.shared.state();
        let State { session, slots, .. } = &mut *state;
        let Some(slot) = slots.get_mut(&self.slot) else {
            return Poll::Ready(Err(lost()));
        };
        let Some(bytes) = slot.incoming.front_mut() else {
            return match slot.id {
                Some(_) => {
                    slot.reader = Some(context.waker().clone());
                    Poll::Pending
                }
                None if slot.lost => Poll::Ready(Err(lost())),
                None => Poll::Ready(Ok(())),
            };
        };
        let count = bytes.len().min(buffer.remaining());
        buffer.put_slice(&bytes[..count]);
        bytes.advance(count);
        if bytes.is_empty() {
            slot.incoming.pop_front();
        }
        if let (true, Some(stream)) = (slot.incoming.is_empty(), slot.id) {
            let reading = true;
            session.handle(now(), Input::Reading { stream, reading });
            self.shared.wake.notify_one();
        }
        Poll::Ready(Ok(()))
    }

    fn poll_write_some(&self, context: &mut Context<'_>, bytes: &[u8]) -> Poll<io::Result<usize>> {
        let mut state = self.shared.state();
        let State { session, slots, .. } = &mut *state;
        let Some(slot) = slots.get_mut(&self.slot).filter(|slot| !slot.lost) else {
            return Poll::Ready(Err(lost()));
        };
        let Some(stream) = slot.id.filter(|_| !bytes.is_empty()) else {
            return Poll::Ready(Ok(bytes.len()));
        };
        let count = session.handle(now(), Input::Write { stream, bytes });
        if count == 0 {
            slot.writer = Some(context.waker().clone());
            return Poll::Pending;
        }
        self.shared.wake.notify_one();
        Poll::Ready(Ok(count))
    }

    fn close(&self) {
        let mut state = self.shared.state();
        state.close(self.slot);
        // Whoever reads it is to know.
        if let Some(slot) = state.slots.get_mut(&self.slot) {
            slot.wake();
        }
        self.shared.wake.notify_one();
    }
}

fn lost() -> io::Error {
    io::Error::new(io::ErrorKind::ConnectionAborted, "the session is over")
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.close();
        self.shared.state().slots.remove(&self.slot);
    }
}

impl fmt::Debug for Stream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Stream({})", self.slot)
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
        // The driver sends what there is, as soon as it can.
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.close();
        Poll::Ready(Ok(()))
    }
}

/// Carries a connection to an app over a stream until either end closes it. An app has
/// what the client sent before that, unless the session is over: then its connection is
/// reset.
pub async fn carry(stream: &Stream, connection: TcpStream) -> io::Result<()> {
    let mut local = Local::new(connection);
    let (reader, writer) = local.connection.split();
    let mut inward = pin!(copy(stream, writer));
    let mut outward = pin!(copy(reader, stream));
    let carried = tokio::select! {
        done = &mut inward => match done {
            Ok(()) => timeout(CLOSING, outward).await.unwrap_or(Ok(())),
            Err(error) => Err(error),
        },
        done = &mut outward => match done {
            Ok(()) => inward.await,
            Err(error) => Err(error),
        },
    };
    local.whole = carried.is_ok();
    carried
}
