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

/// A session's connection, and the next where that is lost.
pub struct Connection<'a> {
    socket: Option<WebSocket>,
    reopen: Box<dyn FnMut(bool) -> Reopening<'a> + Send + 'a>,
    opening: Option<Reopening<'a>>,
}

impl<'a> Connection<'a> {
    /// `reopen` asks for the next, and is given whether the other end has not been heard
    /// for so long that the session is taken to be gone, as [`Driver::is_away`] says.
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

    /// Carries the session as [`Driver::next`] does, over one connection after the other,
    /// so that it never gives [`Happened::Reconnect`].
    pub async fn next(&mut self, driver: &mut Driver) -> Happened {
        loop {
            let opening = async {
                match &mut self.opening {
                    Some(opening) => opening.await,
                    None => pending().await,
                }
            };
            let reopened = tokio::select! {
                happened = driver.next(self.socket.as_mut()) => match happened {
                    Happened::Reconnect => {
                        self.let_go();
                        self.opening = Some((self.reopen)(driver.is_away()));
                        continue;
                    }
                    happened => return happened,
                },
                reopened = opening => reopened,
            };
            self.opening = None;
            match reopened {
                Ok((socket, token)) => {
                    self.socket = Some(socket);
                    driver.handle(Input::Connected { token: &token });
                }
                Err(NotReopened::NotNow) => driver.handle(Input::Disconnected),
                Err(NotReopened::Gone) => driver.handle(Input::Lost),
            }
        }
    }

    /// The WebSocket that there is. It may be of no more use.
    pub fn into_socket(self) -> Option<WebSocket> {
        self.socket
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
