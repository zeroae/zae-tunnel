//! The session to a tunnel, which all streams to its mappings share.

use std::sync::Arc;

use ::http::{Method, Request, StatusCode};
use serde_json::json;
use zae_tunnel_core::{
    grant::Refusal,
    session,
    tunnel::{self, CallError, Event, Input, PROTOCOLS, Role, Settings},
};
use zae_tunnel_native::{
    WebSocket, ask_for_websocket,
    driver::{self, Driver, GrantError, Happened, Link, Stream},
};
use zae_tunnel_types::{
    FurtherGrant, GrantRequest, MappingName, SessionId, SessionRequest, StartedSession, Target,
};

use crate::{Client, Error, error::words, once::Once};

/// What `upstream/aws-client/version.txt` pins, which a build reads: the version of AWS's
/// client that this one was last checked against, and reports as its own.
const VERSION: &str = include_str!("../../../upstream/aws-client/version.txt").trim_ascii();

/// A session that is open.
pub(crate) struct Session {
    link: Link,
    /// What the broker calls it.
    id: SessionId,
    /// The further grants that were asked for.
    grants: Once<MappingName, (), Error>,
}

impl Session {
    /// Has the agent hold a grant for a mapping.
    pub(crate) async fn granted(
        self: &Arc<Session>,
        client: &Client,
        mapping: &MappingName,
    ) -> Result<(), Error> {
        let held = || self.link.holds_grant(mapping.as_str());
        if held() {
            return Ok(());
        }
        let ask = || {
            let (session, client, mapping) = (self.clone(), client.clone(), mapping.clone());
            async move { session.ask(&client, mapping).await }
        };
        let granted = self.grants.get(mapping.clone(), |()| held(), ask).await;
        granted.unwrap_or_else(|| Err(stopped()))
    }

    /// Asks the broker for a further grant, and gives it to the agent.
    async fn ask(&self, client: &Client, mapping: MappingName) -> Result<(), Error> {
        let request = GrantRequest {
            session: self.id.clone(),
            mapping,
        };
        let FurtherGrant { grant } = client
            .call(Method::POST, "/grants", Some(json!(request)))
            .await?;
        let given = self.link.further_grant(&grant).await;
        given.map_err(|error| match error {
            GrantError::NotSent(error) => not_taken(error),
            GrantError::Refused(reason) => Error::Refused(reason),
            GrantError::Lost(why) => Error::SessionLost(words(&why, None)),
        })
    }

    /// Opens a stream to a mapping that the agent holds a grant for.
    pub(crate) fn open(&self, mapping: &MappingName) -> Result<Stream, Error> {
        self.link.open(mapping.as_str()).map_err(not_taken)
    }
}

impl Client {
    /// The session to a mapping's tunnel. It is started if there is none, with a grant for
    /// the mapping.
    pub(crate) async fn session(&self, target: &Target) -> Result<Arc<Session>, Error> {
        let start = || {
            let (client, target) = (self.clone(), target.clone());
            async move {
                let started = client.start(&target).await;
                started.map(Arc::new).map_err(|why| (target.mapping, why))
            }
        };
        let goes_on = |session: &Arc<Session>| !session.link.is_over();
        loop {
            let sessions = &self.0.sessions;
            let started = sessions.get(target.tunnel.clone(), goes_on, start).await;
            match started.unwrap_or_else(|| Err((target.mapping.clone(), stopped()))) {
                Ok(session) => return Ok(session),
                // It is true of the mapping that somebody else wanted.
                Err((mapping, Error::NoSuchMapping(_))) if mapping != target.mapping => {}
                Err((_, why)) => return Err(why),
            }
        }
    }

    /// Starts a session, with a grant for a mapping. It is there once the agent has let
    /// the client in, and lasts while it is kept, or one of its streams.
    async fn start(&self, target: &Target) -> Result<Session, Error> {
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
        let mut socket = self.open_stream(&started.stream_url).await?;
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
        Ok(Session {
            link,
            id: started.session,
            grants: Once::default(),
        })
    }

    /// Opens the WebSocket at a session's stream address.
    async fn open_stream(&self, stream_url: &str) -> Result<WebSocket, Error> {
        let wrong = |why: &str| {
            let broker = self.0.broker.as_str();
            Error::BrokerUnreachable(format!("{broker} answered {why}"))
        };
        // It is reached with TLS, unless it is on this machine, as its broker is.
        let url = match stream_url.split_once("://") {
            Some(("wss", rest)) => format!("https://{rest}"),
            Some(("ws", rest)) if self.0.broker.is_this_machine() => format!("http://{rest}"),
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
            .0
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
        tunnel::Error::UnusableGrant => unusable(),
        error => Error::SessionLost(words(&error.to_string(), None)),
    }
}

/// Why the core did not take a call.
fn not_taken(error: CallError) -> Error {
    match error {
        // As the agent would say of a grant.
        CallError::Unsupported => Error::Refused(Refusal::ProtocolUnsupported),
        CallError::UnusableGrant => unusable(),
        CallError::TooManyStreams => {
            Error::TooManyStreams("the session to the tunnel can have no more at once".into())
        }
        error => Error::SessionLost(error.to_string()),
    }
}

fn stopped() -> Error {
    Error::SessionLost("the program stopped it".into())
}

fn unusable() -> Error {
    Error::BrokerUnreachable("the broker gave a grant that cannot be used".into())
}
