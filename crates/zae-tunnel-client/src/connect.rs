//! A stream to a mapping of a tunnel.

use std::{
    io,
    pin::Pin,
    task::{Context, Poll},
};

use ::http::{Method, Request, StatusCode};
use serde_json::json;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use zae_tunnel_core::{
    session,
    tunnel::{self, CallError, Event, Input, PROTOCOLS, Role, Settings},
};
use zae_tunnel_native::{
    WebSocket, ask_for_websocket,
    driver::{self, Driver, Happened, Link, StreamError},
};
use zae_tunnel_types::{MappingName, SessionRequest, StartedSession, Target, TunnelName};

use crate::{Client, Error, error::words};

/// What `upstream/aws-client/version.txt` pins, which a build reads: the version of AWS's
/// client that this one was last checked against, and reports as its own.
const VERSION: &str = include_str!("../../../upstream/aws-client/version.txt").trim_ascii();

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
    /// Opens a stream to a mapping of a tunnel, by their names. No session is started
    /// before this is called.
    ///
    /// It is open once the agent has let the client in. Whether the agent knows the
    /// mapping shows on the stream, which can be written to at once.
    pub async fn connect(&self, tunnel: &str, mapping: &str) -> Result<Stream, Error> {
        let invalid = |name: &str, why: String| Error::InvalidName(format!("{name:?}: {why}"));
        let target = Target {
            tunnel: tunnel
                .parse::<TunnelName>()
                .map_err(|error| invalid(tunnel, error.to_string()))?,
            mapping: mapping
                .parse::<MappingName>()
                .map_err(|error| invalid(mapping, error.to_string()))?,
        };
        let link = self.session(&target).await?;
        let stream = link.open(target.mapping.as_str());
        Ok(Stream(stream.map_err(not_opened)?))
    }

    /// Starts a session, with a grant for a mapping, and gives what opens its streams
    /// once the agent has let the client in. It lasts while that is there, or a stream.
    async fn session(&self, target: &Target) -> Result<Link, Error> {
        let version = VERSION.into();
        let (link, mut driver) = driver::session(Role::Client { version }, Settings::default());
        let request = SessionRequest {
            target: target.clone(),
            client_key: link.client_key().expect("a client's core has a key"),
            protocols: PROTOCOLS.to_vec(),
        };
        let started: StartedSession = self
            .call(Method::POST, "/sessions", Some(json!(request)))
            .await?;
        driver.handle(Input::Grant {
            grant: &started.grant,
            tunnel_key: started.tunnel_key,
        });
        let mut socket = self.open(&started.stream_url).await?;
        driver.handle(Input::Connected {
            token: &started.token,
        });
        loop {
            match driver.next(Some(&mut socket)).await {
                Happened::Event(Event::Open { .. }) => break,
                Happened::Reconnect => {
                    let why = "the connection closed before the agent answered";
                    return Err(Error::SessionLost(why.into()));
                }
                Happened::Ended(error) => return Err(ended(error)),
                Happened::Event(_) | Happened::Opened { .. } | Happened::Unused => {}
            }
        }
        tokio::spawn(carry(driver, socket));
        Ok(link)
    }

    /// Opens the WebSocket at a session's stream address.
    async fn open(&self, stream_url: &str) -> Result<WebSocket, Error> {
        let wrong = |why: &str| {
            let broker = self.broker.as_str();
            Error::BrokerUnreachable(format!("{broker} answered {why}"))
        };
        // It is reached with TLS, unless it is on this machine, as its broker is.
        let url = match stream_url.split_once("://") {
            Some(("wss", rest)) => format!("https://{rest}"),
            Some(("ws", rest)) if self.broker.is_this_machine() => format!("http://{rest}"),
            _ => return Err(wrong("no address of a session's stream")),
        };
        let parsed = url::Url::parse(&url);
        let parsed = parsed.map_err(|_| wrong("no address of a session's stream"))?;
        if parsed.scheme() == "http" && !zae_tunnel_native::is_this_machine(&parsed) {
            return Err(wrong("an address of a session's stream that has no TLS"));
        }
        let request = Request::get(url).body(Vec::new());
        let mut request = request.map_err(|_| wrong("no address of a session's stream"))?;
        ask_for_websocket(&mut request);
        let lost = Error::SessionLost;
        let (answer, socket) = self
            .http
            .websocket(request)
            .await
            .map_err(|error| lost(error.0))?;
        socket.ok_or_else(|| {
            lost(match answer.status() {
                StatusCode::SWITCHING_PROTOCOLS => "its stream is no WebSocket".into(),
                status => format!("its stream answered {}", status.as_u16()),
            })
        })
    }
}

/// Carries a session until nobody uses it, or it is over.
async fn carry(mut driver: Driver, mut socket: WebSocket) {
    loop {
        match driver.next(Some(&mut socket)).await {
            Happened::Unused | Happened::Ended(_) => break,
            // A session goes on over another connection once there is something to ask
            // for one with.
            Happened::Reconnect => driver.handle(Input::Lost),
            Happened::Event(_) | Happened::Opened { .. } => {}
        }
    }
    drop(driver);
    socket.close().await;
}

/// Why the agent did not let the client in.
fn ended(error: tunnel::Error) -> Error {
    match error {
        tunnel::Error::Refused(reason) => Error::Refused(reason),
        // AWS takes a session for a box that has just gone, and no agent is there.
        tunnel::Error::Session(session::Error::HandshakeTimedOut) | tunnel::Error::TimedOut => {
            Error::TunnelOffline("its agent does not answer".into())
        }
        tunnel::Error::UnusableGrant => {
            Error::BrokerUnreachable("the broker gave a grant that cannot be used".into())
        }
        error => Error::SessionLost(words(&error.to_string(), None)),
    }
}

fn not_opened(error: CallError) -> Error {
    Error::SessionLost(error.to_string())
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
