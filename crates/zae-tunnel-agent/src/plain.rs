//! What serves a session that the box lets in without the tunnel layer: see
//! [Plain access](crate::OwnList#plain-access).

use std::{future::Future, pin::pin};

use tokio::{
    task::JoinSet,
    time::{Instant, Interval, MissedTickBehavior, interval_at},
};
use zae_tunnel_core::{
    arrival::{self, Speaks},
    session::{self, plain},
};
use zae_tunnel_native::{
    WebSocket,
    plain::{Arriving, Driver, Happened, Stream, carry},
};
use zae_tunnel_types::{LocalTarget, MappingName};

use crate::{
    AGENT_VERSION, Error, Event,
    error::words,
    server::{Server, Started, connect, is_over},
};

impl Server {
    /// Serves a session whose document names a mapping that has plain access, until it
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
        let (mut socket, token) = self.first_channel(&open, arriving.client_id()).await?;
        arriving.handle(arrival::Input::Connected { token: &token });

        let named = || self.list.plain_mapping(&started.properties);
        let mut look = self.looks();
        let mut over = pin!(over);
        let mapping = loop {
            tokio::select! {
                event = arriving.next(&mut socket) => match event {
                    arrival::Event::Speaks(Speaks::Plain) => break named(),
                    arrival::Event::Speaks(Speaks::Tunnel) => break None,
                    arrival::Event::Reconnect => arriving.handle(arrival::Input::Lost),
                    arrival::Event::Ended(error) => {
                        self.say(Event::SessionRefused(words(&error.to_string())));
                        let streams = JoinSet::new();
                        self.end(&started.session_id, Some(socket), is_over(&error), streams)
                            .await;
                        return Ok(());
                    }
                },
                () = &mut over => {
                    self.say(Event::SessionRefused("AWS ended it".into()));
                    self.end(&started.session_id, Some(socket), true, JoinSet::new())
                        .await;
                    return Ok(());
                }
                _ = look.tick() => if named().is_none() {
                    break None;
                }
            }
        };
        match mapping {
            Some(mapping) => {
                self.serve_plain(started, mapping, arriving.into_plain(), socket, over)
                    .await;
            }
            // It waits no longer for a client to say what it has no grant for.
            None => {
                let role = self.role(&started);
                let tunnel = arriving.into_tunnel(role, self.settings.tunnel.clone());
                self.serve_tunnel(started.session_id, tunnel, socket, &open, over)
                    .await;
            }
        }
        Ok(())
    }

    /// Serves a session with no tunnel layer for as long as its mapping has plain access.
    async fn serve_plain(
        &self,
        started: Started,
        mapping: MappingName,
        mut driver: Driver,
        mut socket: WebSocket,
        over: impl Future<Output = ()> + Send,
    ) {
        self.say(Event::PlainSessionOpen(mapping.as_str().to_owned()));
        let target = || self.list.plain_target(&mapping, &started.properties);
        let mut look = self.looks();
        let mut rate_cap = self.settings.configuration.rate_cap();
        driver.handle(plain::Input::RateCap(*rate_cap.borrow_and_update()));
        let mut streams = JoinSet::new();
        let mut over = pin!(over);
        let ended = loop {
            tokio::select! {
                // AWS says that it ended.
                () = &mut over => break Some(plain::Error::Session(session::Error::Lost)),
                happened = driver.next(&mut socket) => match happened {
                    Happened::Opened(stream) => match target() {
                        Some(target) => {
                            streams.spawn(serve_stream(stream, target));
                        }
                        None => break None,
                    },
                    Happened::Open => {}
                    Happened::Reconnect => driver.handle(plain::Input::Lost),
                    Happened::Ended(error) => break Some(error),
                },
                _ = look.tick() => if target().is_none() {
                    break None;
                },
                Ok(()) = rate_cap.changed() => {
                    driver.handle(plain::Input::RateCap(*rate_cap.borrow_and_update()));
                }
                Some(_) = streams.join_next() => {}
            }
        };
        let why = match &ended {
            Some(error) => words(&error.to_string()),
            None => "its mapping has no plain access any more".into(),
        };
        self.say(Event::SessionEnded(why));
        let over = matches!(&ended, Some(plain::Error::Session(error)) if is_over(error));
        // The streams know, and have what came in.
        drop(driver);
        self.end(&started.session_id, Some(socket), over, streams)
            .await;
    }

    /// When to look again at what the box decides, from now.
    fn looks(&self) -> Interval {
        let look = self.settings.look;
        let mut looks = interval_at(Instant::now() + look, look);
        looks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        looks
    }
}

/// Connects a stream to its session's mapping, and carries it until either closes it.
async fn serve_stream(stream: Stream, target: LocalTarget) {
    if let Some(connection) = connect(&target).await {
        // Both ends know of an error.
        let _ = carry(&stream, connection).await;
    }
}
