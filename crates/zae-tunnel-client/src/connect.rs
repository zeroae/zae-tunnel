//! A stream to a service of a tunnel.

use std::{
    io,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};

use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::TcpStream,
};
use zae_tunnel_native::{
    carry,
    driver::{self, StreamError},
};
use zae_tunnel_types::Target;

use crate::{
    Client, Encryption, Error, error::words, kept::Using, rate::RateCap, session::Use,
    tunnels::target,
};

/// One stream of bytes to an app on a device, over which a program talks to it as over a
/// connection of its own. What crosses the network is encrypted, and only the device can
/// read it.
///
/// What it was given to send still goes out once it is dropped, as far as the program
/// lives on, unless the app sends something that nobody reads: as with a connection, that
/// breaks it off. To be sure that the app has it, shut it down, and read to its end.
///
/// Its errors are as those of a connection, and have an [`Error`] inside, if
/// there is a name for what happened: `Refused` where the agent refuses the service, or
/// closes the stream as its grant ran out, and `SessionLost`. [`Error::of`] gives it.
#[derive(Debug)]
pub struct Stream {
    stream: driver::Stream,
    using: Using,
    _rate_cap: Arc<RateCap>,
    _use: Arc<Use>,
}

impl Client {
    /// Opens a stream to a service of a tunnel, by their names, in the client's session
    /// to the tunnel. If there is none, one is started, and none before this is called.
    ///
    /// The stream is open once the agent has let the client in, and has the broker's
    /// grant for the service. Whether the agent knows the service shows on the stream,
    /// which can be written to at once.
    pub async fn connect(&self, tunnel: &str, service: &str) -> Result<Stream, Error> {
        self.open(&target(tunnel, service)?).await
    }

    /// Opens a stream to a service.
    pub(crate) async fn open(&self, target: &Target) -> Result<Stream, Error> {
        let using = self.session(target).await?;
        self.0.rate_cap.applies_to(&using.session);
        using.session.granted(self, &target.service).await?;
        let (stream, its_use) = using.session.open(self, &target.service)?;
        Ok(Stream {
            stream,
            using,
            _rate_cap: self.0.rate_cap.clone(),
            _use: its_use,
        })
    }
}

impl Stream {
    /// How its session is encrypted.
    pub fn encryption(&self) -> &Encryption {
        self.using.session.encryption()
    }

    /// Whether it is the first stream that the client has of its session.
    pub(crate) fn is_first(&self) -> bool {
        self.using.first
    }

    /// Carries a connection, until both ways are done.
    pub(crate) async fn carry(&self, connection: TcpStream) -> io::Result<()> {
        carry(&self.stream, connection).await.map_err(named)
    }
}

/// An error of a stream's, with its name inside.
fn named(error: io::Error) -> io::Error {
    let named = match StreamError::of(&error) {
        Some(StreamError::Refused(reason)) => Error::Refused(*reason),
        Some(StreamError::Lost(why)) => Error::SessionLost(words(why, None)),
        Some(StreamError::Reset) | None => return error,
    };
    io::Error::new(error.kind(), named)
}

impl AsyncRead for Stream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let read = Pin::new(&mut self.stream).poll_read(context, buffer);
        read.map_err(named)
    }
}

impl AsyncWrite for Stream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write(context, bytes);
        written.map_err(named)
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream)
            .poll_flush(context)
            .map_err(named)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        let shut_down = Pin::new(&mut self.stream).poll_shutdown(context);
        shut_down.map_err(named)
    }
}
