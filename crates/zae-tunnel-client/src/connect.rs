//! A stream to a mapping of a tunnel.

use std::{
    io,
    pin::Pin,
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
use zae_tunnel_types::{MappingName, Target, TunnelName};

use crate::{Client, Error, error::words};

/// One stream of bytes to an app on a box, over which a program talks to it as over a
/// connection of its own. What crosses the network is encrypted, and only the box can
/// read it.
///
/// What it was given to send still goes out once it is dropped, as far as the program
/// lives on. Its errors are as those of a connection, and have an [`Error`] inside, if
/// there is a name for what happened: `Refused` where the agent refuses the mapping, and
/// `SessionLost`. [`Error::of`] gives it.
#[derive(Debug)]
pub struct Stream(driver::Stream);

impl Client {
    /// Opens a stream to a mapping of a tunnel, by their names, in the client's session
    /// to the tunnel. If there is none, one is started, and none before this is called.
    ///
    /// The stream is open once the agent has let the client in, and has the broker's
    /// grant for the mapping. Whether the agent knows the mapping shows on the stream,
    /// which can be written to at once.
    pub async fn connect(&self, tunnel: &str, mapping: &str) -> Result<Stream, Error> {
        self.open(&target(tunnel, mapping)?).await
    }

    /// Opens a stream to a mapping.
    pub(crate) async fn open(&self, target: &Target) -> Result<Stream, Error> {
        let session = self.session(target).await?;
        session.granted(self, &target.mapping).await?;
        Ok(Stream(session.open(&target.mapping)?))
    }
}

impl Stream {
    /// Carries a connection, until both ways are done.
    pub(crate) async fn carry(&self, connection: TcpStream) -> io::Result<()> {
        carry(&self.0, connection).await.map_err(named)
    }
}

/// A mapping, by its tunnel's name and its own.
pub(crate) fn target(tunnel: &str, mapping: &str) -> Result<Target, Error> {
    let invalid = |name: &str, why: String| Error::InvalidName(format!("{name:?}: {why}"));
    Ok(Target {
        tunnel: tunnel
            .parse::<TunnelName>()
            .map_err(|error| invalid(tunnel, error.to_string()))?,
        mapping: mapping
            .parse::<MappingName>()
            .map_err(|error| invalid(mapping, error.to_string()))?,
    })
}
impl Error {
    /// The error that one of a [`Stream`]'s has inside.
    pub fn of(error: &io::Error) -> Option<&Error> {
        error.get_ref()?.downcast_ref()
    }
}

/// An error of a stream's, with its name inside.
fn named(error: io::Error) -> io::Error {
    let inside = error.get_ref().and_then(|it| it.downcast_ref());
    let named = match inside {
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
        let read = Pin::new(&mut self.0).poll_read(context, buffer);
        read.map_err(named)
    }
}

impl AsyncWrite for Stream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.0).poll_write(context, bytes);
        written.map_err(named)
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(context).map_err(named)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(context).map_err(named)
    }
}
