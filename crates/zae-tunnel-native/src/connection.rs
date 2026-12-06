//! The connections that a session is carried over, one after the other.

use std::{
    future::{Future, pending},
    pin::Pin,
    time::Duration,
};

use tokio::time::timeout;
use zae_tunnel_core::tunnel::Input;

use crate::{
    WebSocket,
    driver::{Driver, Happened},
};

/// A session's driver, which a [`Connection`] carries over one connection after the other.
pub trait Reconnects {
    /// What its caller acts on.
    type Happened;

    /// Carries the session until there is something to act on, over the WebSocket there
    /// is, or with none while another is asked for. It may be dropped before, and called
    /// again.
    fn carry<'a>(
        &'a mut self,
        socket: Option<&'a mut WebSocket>,
    ) -> impl Future<Output = Self::Happened> + Send + 'a;

    /// Whether it is that the connection is lost, and another is wanted now.
    fn wants_another(happened: &Self::Happened) -> bool;

    /// Whether the other end has not been heard for so long that the session is taken to
    /// be gone. A driver that knows no such limit says no: its caller has one.
    fn is_away(&mut self) -> bool;

    /// Another connection is open, with this token.
    fn connected(&mut self, token: &str);

    /// There is no other connection for now.
    fn disconnected(&mut self);

    /// The session is gone.
    fn lost(&mut self);
}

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
        Driver::is_away(self)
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

/// How long another connection may take to open.
const OPENING: Duration = Duration::from_secs(15);

/// Why there is no other connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotReopened {
    /// There may be one later. The core says when to ask again.
    NotNow,
    /// The session is gone.
    Gone,
}

/// Another connection that is open, and its token.
pub type Reopened = Result<(WebSocket, String), NotReopened>;

type Reopening<'a> = Pin<Box<dyn Future<Output = Reopened> + Send + 'a>>;

/// The channel that a session is ended on.
pub enum LastChannel {
    /// The one that it was carried over.
    Carried(WebSocket),
    /// One that opened after the session was carried for the last time, with its token:
    /// nothing has crossed it, not even the message that has to come first.
    Opened { socket: WebSocket, token: String },
}

/// A session's connection, and the next where that is lost.
pub struct Connection<'a> {
    socket: Option<WebSocket>,
    reopen: Box<dyn FnMut(bool) -> Reopening<'a> + Send + 'a>,
    opening: Option<Reopening<'a>>,
}

impl<'a> Connection<'a> {
    /// `reopen` asks for the next, and is given whether the other end has not been heard
    /// for so long that the session is taken to be gone, as [`Reconnects::is_away`] says.
    pub fn new<O, F>(socket: WebSocket, mut reopen: O) -> Connection<'a>
    where
        O: FnMut(bool) -> F + Send + 'a,
        F: Future<Output = Reopened> + Send + 'a,
    {
        Connection {
            socket: Some(socket),
            reopen: Box::new(move |away| {
                let opening = timeout(OPENING, reopen(away));
                Box::pin(async { opening.await.unwrap_or(Err(NotReopened::NotNow)) })
            }),
            opening: None,
        }
    }

    /// Carries the session as [`Reconnects::carry`] does, over one connection after the
    /// other, so that it never gives what [`Reconnects::wants_another`] says yes to, such
    /// as [`Happened::Reconnect`].
    pub async fn next<D: Reconnects>(&mut self, driver: &mut D) -> D::Happened {
        loop {
            let opening = async {
                match &mut self.opening {
                    Some(opening) => opening.await,
                    None => pending().await,
                }
            };
            let reopened = tokio::select! {
                happened = driver.carry(self.socket.as_mut()) => {
                    if !D::wants_another(&happened) {
                        return happened;
                    }
                    let away = driver.is_away();
                    self.let_go();
                    self.opening = Some((self.reopen)(away));
                    continue;
                }
                reopened = opening => reopened,
            };
            self.opening = None;
            match reopened {
                Ok((socket, token)) => {
                    self.socket = Some(socket);
                    driver.connected(&token);
                }
                Err(NotReopened::NotNow) => driver.disconnected(),
                Err(NotReopened::Gone) => driver.lost(),
            }
        }
    }

    /// The WebSocket that there is. It may be of no more use.
    pub fn into_socket(self) -> Option<WebSocket> {
        self.socket
    }

    /// A channel to end the session on, once it is carried no more: the one there is,
    /// else the one being opened, else one more, asked for now. Each call after that asks
    /// for another. It asks as for a session whose other end is not away, since nobody
    /// waits on that end any more.
    pub async fn last_channel(&mut self) -> Result<LastChannel, NotReopened> {
        if let Some(socket) = self.socket.take() {
            return Ok(LastChannel::Carried(socket));
        }
        let opening = match self.opening.take() {
            Some(opening) => opening,
            None => (self.reopen)(false),
        };
        let (socket, token) = opening.await?;
        Ok(LastChannel::Opened { socket, token })
    }

    /// Nobody waits for the goodbye of one that may be dead.
    fn let_go(&mut self) {
        if let Some(socket) = self.socket.take() {
            tokio::spawn(socket.close());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use zae_tunnel_core::{backoff, tunnel::Settings};

    use super::OPENING;

    /// How long a client may be suspended and keep its session, as decision 45 of #51
    /// promises: less than this.
    const SUSPENSION: Duration = Duration::from_secs(20 * 60);

    /// The core's `away` leaves a client suspended for just under its promise time for
    /// three attempts at another connection, two of which AWS lets fail, after the quiet
    /// before a ping of an idle session and the time the ping waits for its answer: the
    /// margin of decision 45, which `docs/research/2026-12-04-aws-session-behaviour.md`
    /// counts too.
    #[test]
    fn the_default_away_leaves_a_resume_three_attempts_at_a_connection() {
        let settings = Settings::default();
        let answer = settings.session.answer_timeout.unwrap();
        let first = backoff::longer(0);
        let waits = Duration::from_millis(first + backoff::longer(first));
        let needs = SUSPENSION + settings.ping_idle + answer + 3 * OPENING + waits;
        assert!(settings.away >= needs, "{:?} < {needs:?}", settings.away);
    }
}
