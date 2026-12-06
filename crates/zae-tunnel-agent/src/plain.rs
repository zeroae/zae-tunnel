//! What serves a session that the device lets in without the tunnel layer: see
//! [Plain access](crate::OwnList#plain-access).

use std::{future::Future, pin::pin};

use tokio::{
    task::JoinSet,
    time::{Instant, Interval, MissedTickBehavior, interval_at, sleep_until},
};
use zae_tunnel_core::{
    arrival::{self, Speaks},
    session::{self, plain},
};
use zae_tunnel_native::{
    Connection, WebSocket,
    plain::{Arriving, Driver, Happened, Stream, carry},
};
use zae_tunnel_types::{LocalTarget, ServiceName};

use crate::{
    AGENT_VERSION, Error, Event,
    error::words,
    server::{Server, Started, UNHEARD, connect, is_over},
};

impl Server {
    /// Serves a session whose document names a service that has plain access, until it
    /// ends. Its client may have a grant all the same.
    pub(crate) async fn serve_either<O, F>(
        &self,
        started: Started,
        open: O,
        over: impl Future<Output = ()> + Send,
    ) -> Result<(), Error>
    where
        O: Fn(String) -> F + Send + Sync,
        F: Future<Output = Result<(WebSocket, String), Error>> + Send,
    {
        let role = session::Role::Agent {
            version: AGENT_VERSION.into(),
            instance_id: self.instance_id.clone(),
            session_id: started.session_id.clone(),
            properties: started.properties.clone(),
        };
        let settings = session::Settings {
            handshake_timeout: self.settings.tunnel.session.handshake_timeout,
            ..session::Settings::default()
        };
        let mut arriving = Arriving::new(role, settings);
        let (socket, token) = self.first_channel(&open, arriving.client_id()).await?;
        arriving.handle(arrival::Input::Connected { token: &token });
        let mut connection = self.connection(socket, &open, arriving.client_id());

        let named = || self.list.plain_service(&started.properties);
        let mut look = self.looks();
        let away = sleep_until(self.first_look());
        let mut away = pin!(away);
        let mut over = pin!(over);
        let service = loop {
            let (why, ended_by_aws) = tokio::select! {
                event = connection.next(&mut arriving) => match event {
                    arrival::Event::Speaks(Speaks::Plain) => break named(),
                    arrival::Event::Speaks(Speaks::Tunnel) => break None,
                    // The connection asks for another itself.
                    arrival::Event::Reconnect => continue,
                    arrival::Event::Ended(error) => {
                        let why = words(&error.to_string());
                        (why, is_over(&error))
                    }
                },
                () = &mut over => ("AWS ended it".into(), true),
                () = &mut away => match self.look_again(arriving.unheard()) {
                    Some(at) => {
                        away.as_mut().reset(at);
                        continue;
                    }
                    None => (UNHEARD.into(), false),
                },
                _ = look.tick() => if named().is_none() {
                    break None;
                } else {
                    continue;
                }
            };
            self.say(Event::SessionRefused(why));
            let ids = (started.session_id.as_str(), arriving.client_id());
            self.end((ids.0, &ids.1), connection, ended_by_aws, JoinSet::new())
                .await;
            return Ok(());
        };
        match service {
            Some(service) => {
                let plain = arriving.into_plain();
                self.serve_plain(started, service, plain, connection, over)
                    .await;
            }
            // It waits no longer for a client to say what it has no grant for.
            None => {
                let role = self.role(&started);
                let tunnel = arriving.into_tunnel(role, self.settings.tunnel.clone());
                self.serve_tunnel(started.session_id, tunnel, connection, over)
                    .await;
            }
        }
        Ok(())
    }

    /// Serves a session with no tunnel layer for as long as its service has plain access,
    /// over the channel of its connection and those after it, and while its client is
    /// heard from as often as one of a session with the tunnel layer has to be. AWS's
    /// client of now says nothing while it carries nothing, so a client that is quiet for
    /// that long is taken to be gone, as one that died is.
    async fn serve_plain(
        &self,
        started: Started,
        service: ServiceName,
        mut driver: Driver,
        mut connection: Connection<'_>,
        over: impl Future<Output = ()> + Send,
    ) {
        self.say(Event::PlainSessionOpen(service.as_str().to_owned()));
        let target = || self.list.plain_target(&service, &started.properties);
        let mut look = self.looks();
        let mut rate_cap = self.settings.configuration.rate_cap();
        driver.handle(plain::Input::RateCap(*rate_cap.borrow_and_update()));
        let mut streams = JoinSet::new();
        let away = sleep_until(self.first_look());
        let mut away = pin!(away);
        let mut over = pin!(over);
        let ended = loop {
            tokio::select! {
                // AWS says that it ended.
                () = &mut over => break Ended::By(plain::Error::Session(session::Error::Lost)),
                happened = connection.next(&mut driver) => match happened {
                    Happened::Opened(stream) => match target() {
                        Some(target) => {
                            streams.spawn(serve_stream(stream, target));
                        }
                        None => break Ended::NoPlainAccess,
                    },
                    // The connection asks for another itself.
                    Happened::Open | Happened::Reconnect => {}
                    Happened::Ended(error) => break Ended::By(error),
                },
                () = &mut away => match self.look_again(driver.unheard()) {
                    Some(at) => away.as_mut().reset(at),
                    None => break Ended::Unheard,
                },
                _ = look.tick() => if target().is_none() {
                    break Ended::NoPlainAccess;
                },
                Ok(()) = rate_cap.changed() => {
                    driver.handle(plain::Input::RateCap(*rate_cap.borrow_and_update()));
                }
                Some(_) = streams.join_next() => {}
            }
        };
        let why = match &ended {
            Ended::By(error) => words(&error.to_string()),
            Ended::NoPlainAccess => "its service has no plain access any more".into(),
            Ended::Unheard => UNHEARD.into(),
        };
        self.say(Event::SessionEnded(why));
        let over = matches!(&ended, Ended::By(plain::Error::Session(error)) if is_over(error));
        let client_id = driver.client_id();
        // The streams know, and have what came in.
        drop(driver);
        self.end((&started.session_id, &client_id), connection, over, streams)
            .await;
    }

    /// When to look again at what the device decides, from now.
    fn looks(&self) -> Interval {
        let look = self.settings.look;
        let mut looks = interval_at(Instant::now() + look, look);
        looks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        looks
    }
}

/// Why the agent ends a plain session.
enum Ended {
    By(plain::Error),
    NoPlainAccess,
    /// Its client was not heard from for too long.
    Unheard,
}

/// Connects a stream to its session's service, and carries it until either closes it.
async fn serve_stream(stream: Stream, target: LocalTarget) {
    if let Some(connection) = connect(&target).await {
        // Both ends know of an error.
        let _ = carry(&stream, connection).await;
    }
}
