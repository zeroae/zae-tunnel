//! The tunnel's stream as an edge opens it, ended from outside when its session ends.
use std::{
    io,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};
use zae_tunnel_client::{AccessToken, Client, Stream};

pub struct Tunnel {
    client: Client,
    /// To test a slow connect: wait this long before asking the broker.
    delay: Duration,
}

impl Tunnel {
    pub fn new(broker: &str, token: String) -> Tunnel {
        let client = Client::new(broker, move || std::future::ready(Ok(AccessToken::new(token.clone())))).unwrap();
        Tunnel { client, delay: crate::millis("EDGE_TEST_CONNECT_DELAY_MS", 0) }
    }

    pub async fn open(&self, service: &str, cancel: &CancellationToken) -> io::Result<Guarded> {
        if !self.delay.is_zero() {
            tokio::time::sleep(self.delay).await;
        }
        let inner = self.client.connect("home", service).await.map_err(io::Error::other)?;
        Ok(Guarded { inner, cancelled: Box::pin(cancel.clone().cancelled_owned()) })
    }
}

/// A stream that fails, whatever is asked of it, once its session has ended.
pub struct Guarded {
    inner: Stream,
    cancelled: Pin<Box<WaitForCancellationFutureOwned>>,
}

impl std::fmt::Debug for Guarded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Guarded")
    }
}

impl Guarded {
    fn ended(&mut self, cx: &mut Context<'_>) -> Poll<io::Error> {
        self.cancelled.as_mut().poll(cx).map(|_| io::Error::new(io::ErrorKind::ConnectionAborted, "the session ended"))
    }
}

impl AsyncRead for Guarded {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        if let Poll::Ready(e) = self.ended(cx) {
            return Poll::Ready(Err(e));
        }
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for Guarded {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        if let Poll::Ready(e) = self.ended(cx) {
            return Poll::Ready(Err(e));
        }
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

use std::future::Future;
