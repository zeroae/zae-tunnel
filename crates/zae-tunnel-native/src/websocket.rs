//! A WebSocket, as a core's driver uses one.

use std::{
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};

use bytes::Bytes;
use futures_util::{Sink, Stream, future::poll_fn};
use http::{HeaderValue, Request, Response, StatusCode, header};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    time::{Instant, timeout},
};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{
        Error, Message,
        handshake::{client::generate_key, derive_accept_key},
        protocol::{Role, WebSocketConfig},
    },
};
use zae_tunnel_core::session::Frame;

use crate::{Http, Unreachable};

/// How long a WebSocket may take to open.
const OPENING: Duration = Duration::from_secs(30);

/// How long a frame may take to be sent.
const SENDING: Duration = Duration::from_secs(10);

/// How long a goodbye may take.
const CLOSING: Duration = Duration::from_secs(2);

/// More than any message of AWS's service, whose own are far below.
const LARGEST_MESSAGE: usize = 1 << 20;

/// How much of an answer that is no WebSocket is read, to say why.
const LARGEST_REASON: usize = 4096;

/// What a WebSocket runs on.
trait Connection: AsyncRead + AsyncWrite + Send + Unpin {}

impl<T: AsyncRead + AsyncWrite + Send + Unpin> Connection for T {}

/// What is told of all that crosses a WebSocket.
pub trait Watch: Send {
    fn sent(&self, frame: &Frame);
    fn received(&self, frame: &Frame);
    /// It is closed, by this end or the other.
    fn closed(&self, by_this_end: bool);
}

/// A WebSocket that is open. It is of no use once it failed or closed.
pub struct WebSocket {
    socket: WebSocketStream<Box<dyn Connection>>,
    watch: Option<Box<dyn Watch>>,
    /// Since when a frame waits to be sent.
    sending: Option<Instant>,
}

/// What came in.
#[derive(Debug)]
pub enum Incoming {
    /// A message, as text or as binary.
    Message(Bytes),
    /// A frame of the WebSocket's own, which says that the other end is there.
    Alive,
    /// The WebSocket is closed, or failed.
    Closed,
}

/// What became of a WebSocket.
#[derive(Debug)]
pub enum Turn {
    Incoming(Incoming),
    /// What was to be sent is sent, and there is room for more.
    Sent,
}

impl WebSocket {
    /// One on a connection that has asked for it, and was answered with one.
    pub async fn client<C>(connection: C) -> WebSocket
    where
        C: AsyncRead + AsyncWrite + Send + Unpin + 'static,
    {
        WebSocket::on(Box::new(connection), Role::Client).await
    }

    /// The other end of it.
    pub async fn server<C>(connection: C) -> WebSocket
    where
        C: AsyncRead + AsyncWrite + Send + Unpin + 'static,
    {
        WebSocket::on(Box::new(connection), Role::Server).await
    }

    async fn on(connection: Box<dyn Connection>, role: Role) -> WebSocket {
        let config = WebSocketConfig::default()
            .max_message_size(Some(LARGEST_MESSAGE))
            .max_frame_size(Some(LARGEST_MESSAGE));
        WebSocket {
            socket: WebSocketStream::from_raw_socket(connection, role, Some(config)).await,
            watch: None,
            sending: None,
        }
    }

    /// This one, with somebody told of what crosses it.
    pub fn watched(self, watch: Box<dyn Watch>) -> WebSocket {
        WebSocket {
            watch: Some(watch),
            ..self
        }
    }

    /// Whether there is room for a frame.
    pub fn has_room(&self) -> bool {
        self.sending.is_none()
    }

    /// Whether what is to be sent takes too long.
    pub fn is_stuck(&self) -> bool {
        self.sending.is_some_and(|since| since.elapsed() > SENDING)
    }

    /// Takes a frame to send, where there is room. [`turn`](Self::turn) sends it. What
    /// fails shows there too.
    pub fn put(&mut self, frame: Frame) {
        if let Some(watch) = &self.watch {
            watch.sent(&frame);
        }
        self.start(match frame {
            Frame::Text(text) => Message::Text(text.into()),
            Frame::Binary(bytes) => Message::Binary(bytes),
        });
    }

    fn start(&mut self, message: Message) {
        // It is ready: what went before it is flushed. What fails here fails again.
        let _ = Pin::new(&mut self.socket).start_send(message);
        self.sending = Some(Instant::now());
    }

    /// Sends what there is to send, and gives what comes in. Nothing is lost when it is
    /// dropped before it is done.
    pub async fn turn(&mut self) -> Turn {
        poll_fn(|context| self.poll_turn(context)).await
    }

    fn poll_turn(&mut self, context: &mut Context<'_>) -> Poll<Turn> {
        let closed = Turn::Incoming(Incoming::Closed);
        if self.sending.is_some() {
            match Pin::new(&mut self.socket).poll_flush(context) {
                Poll::Ready(Ok(())) => {
                    self.sending = None;
                    return Poll::Ready(Turn::Sent);
                }
                Poll::Ready(Err(_)) => return Poll::Ready(self.gone(closed)),
                Poll::Pending => {}
            }
        }
        let Poll::Ready(frame) = Pin::new(&mut self.socket).poll_next(context) else {
            return Poll::Pending;
        };
        let frame = match frame {
            Some(Ok(Message::Text(text))) => Frame::Text(text.to_string()),
            Some(Ok(Message::Binary(bytes))) => Frame::Binary(bytes),
            Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_))) => {
                return Poll::Ready(Turn::Incoming(Incoming::Alive));
            }
            Some(Ok(Message::Close(_)) | Err(_)) | None => return Poll::Ready(self.gone(closed)),
        };
        if let Some(watch) = &self.watch {
            watch.received(&frame);
        }
        Poll::Ready(Turn::Incoming(Incoming::Message(match frame {
            Frame::Text(text) => text.into(),
            Frame::Binary(bytes) => bytes,
        })))
    }

    fn gone(&self, turn: Turn) -> Turn {
        if let Some(watch) = &self.watch {
            watch.closed(false);
        }
        turn
    }

    /// Sends a frame, and reads nothing meanwhile.
    pub async fn send(&mut self, frame: Frame) -> Result<(), Unreachable> {
        self.flushed().await?;
        self.put(frame);
        self.flushed().await
    }

    /// Asks the other end to say that it is there.
    pub async fn ping(&mut self) -> Result<(), Unreachable> {
        self.flushed().await?;
        self.start(Message::Ping(Bytes::from_static(b"keepalive")));
        self.flushed().await
    }

    async fn flushed(&mut self) -> Result<(), Unreachable> {
        let flush = poll_fn(|context| Pin::new(&mut self.socket).poll_flush(context));
        let flushed: Result<(), Error> = timeout(SENDING, flush)
            .await
            .map_err(|_| Unreachable("a channel takes nothing".into()))?;
        self.sending = None;
        flushed.map_err(|error| Unreachable(error.to_string()))
    }

    /// The next of what comes in. Nothing is lost when it is dropped before it is there.
    pub async fn next(&mut self) -> Incoming {
        loop {
            if let Turn::Incoming(incoming) = self.turn().await {
                return incoming;
            }
        }
    }

    /// Says goodbye, to whoever is there to hear it.
    pub async fn close(mut self) {
        if let Some(watch) = &self.watch {
            watch.closed(true);
        }
        let _ = timeout(CLOSING, self.socket.close(None)).await;
    }
}

/// Makes a request, which is a `GET` with no body, one for a WebSocket.
pub fn ask_for_websocket(request: &mut Request<Vec<u8>>) {
    let key = generate_key();
    for (name, value) in [
        (header::CONNECTION, "Upgrade"),
        (header::UPGRADE, "websocket"),
        (header::SEC_WEBSOCKET_VERSION, "13"),
        (header::SEC_WEBSOCKET_KEY, &key),
    ] {
        let value = HeaderValue::from_str(value).expect("ASCII is a header's value");
        request.headers_mut().insert(name, value);
    }
}

impl Http {
    /// Sends a request that asks for a WebSocket. There is none where the answer is
    /// another, whose body is the first of what says why, or is none to that request.
    pub async fn websocket(
        &self,
        request: Request<Vec<u8>>,
    ) -> Result<(Response<Vec<u8>>, Option<WebSocket>), Unreachable> {
        let host = request.uri().host().unwrap_or_default().to_owned();
        let opened = timeout(OPENING, self.upgraded(request)).await;
        opened.unwrap_or_else(|_| Err(Unreachable(format!("{host}: it takes too long"))))
    }

    async fn upgraded(
        &self,
        request: Request<Vec<u8>>,
    ) -> Result<(Response<Vec<u8>>, Option<WebSocket>), Unreachable> {
        let host = request.uri().host().unwrap_or_default().to_owned();
        let key = request.headers().get(header::SEC_WEBSOCKET_KEY).cloned();
        let mut answer = self.upgrade(request).await?;
        let mut response = Response::new(Vec::new());
        *response.status_mut() = answer.status();
        *response.headers_mut() = answer.headers().clone();
        if response.status() != StatusCode::SWITCHING_PROTOCOLS {
            let body = answer.chunk().await.ok().flatten().unwrap_or_default();
            *response.body_mut() = body[..body.len().min(LARGEST_REASON)].to_vec();
            return Ok((response, None));
        }
        let accept = response.headers().get(header::SEC_WEBSOCKET_ACCEPT);
        let wanted = key.map(|key| derive_accept_key(key.as_bytes()));
        if accept.map(HeaderValue::as_bytes) != wanted.as_deref().map(str::as_bytes) {
            return Ok((response, None));
        }
        let failed = |_| Unreachable(format!("{host}: it did not open"));
        let upgraded = answer.upgrade().await.map_err(failed)?;
        Ok((response, Some(WebSocket::client(upgraded).await)))
    }
}
