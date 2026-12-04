//! The session to a tunnel, which all streams to its mappings share.

use std::{
    fmt,
    sync::{
        Arc, Mutex, PoisonError, Weak,
        atomic::{AtomicBool, Ordering},
    },
};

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

use crate::{AccessToken, Client, Error, error::words, rate::RateCaps};

/// What `upstream/aws-client/version.txt` pins, which a build reads: the version of AWS's
/// client that this one was last checked against, and reports as its own.
const VERSION: &str = include_str!("../../../upstream/aws-client/version.txt").trim_ascii();

/// A session that is open. It lasts while it is kept, or one of its streams.
pub(crate) struct Session {
    link: Link,
    /// What the broker calls it.
    id: SessionId,
    /// No other client is to have it from now on.
    unshared: AtomicBool,
    pub(crate) rate_caps: RateCaps,
    uses: Mutex<Vec<Weak<Use>>>,
}

/// What a stream uses a session for, as long as a program has the stream.
pub(crate) struct Use {
    mapping: MappingName,
    /// Who opened it, and calls the broker for it.
    caller: Client,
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
            async move {
                let token = client.access_token().await?;
                session.ask(&client, &token, mapping).await
            }
        };
        let key = (self.id.clone(), mapping.clone());
        let granted = client.0.grants.get(key, |()| held(), ask).await;
        granted.unwrap_or_else(|| Err(stopped()))
    }

    /// Asks the broker for a further grant, and gives it to the agent, unless that holds
    /// one for the mapping.
    pub(crate) async fn ask(
        &self,
        client: &Client,
        token: &AccessToken,
        mapping: MappingName,
    ) -> Result<(), Error> {
        let grant = self.fetch(client, token, &mapping).await?;
        if self.link.holds_grant(mapping.as_str()) {
            return Ok(());
        }
        let given = self.link.further_grant(&grant).await;
        given.map_err(|error| match error {
            GrantError::NotSent(error) => not_taken(error),
            GrantError::Refused(reason) => Error::Refused(reason),
            GrantError::Lost(why) => Error::SessionLost(words(&why, None)),
        })
    }

    async fn fetch(
        &self,
        client: &Client,
        token: &AccessToken,
        mapping: &MappingName,
    ) -> Result<String, Error> {
        let request = GrantRequest {
            session: self.id.clone(),
            mapping: mapping.clone(),
        };
        let FurtherGrant { grant } = client
            .call_with(token, Method::POST, "/grants", Some(json!(request)))
            .await?;
        Ok(grant)
    }

    /// Gives the agent a fresh grant for a mapping, where one of those who have a stream to
    /// it gets one. Where none does, the core asks again.
    async fn renew(&self, mapping: &str) {
        for caller in self.callers(mapping) {
            let fetched = async {
                let token = caller.access_token().await?;
                let mapping = mapping.parse().map_err(|_| stopped())?;
                self.fetch(&caller, &token, &mapping).await
            };
            if let Ok(grant) = fetched.await {
                // Its answer is the core's to act on.
                let _ = self.link.further_grant(&grant).await;
                return;
            }
        }
    }

    /// Those who have a stream to a mapping, each once.
    fn callers(&self, mapping: &str) -> Vec<Client> {
        let mut callers: Vec<Client> = Vec::new();
        for its_use in self
            .uses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
        {
            let Some(its_use) = its_use.upgrade() else {
                continue;
            };
            let token = &its_use.caller.0.access_token;
            let known = |it: &Client| Arc::ptr_eq(&it.0.access_token, token);
            if its_use.mapping.as_str() == mapping && !callers.iter().any(known) {
                callers.push(its_use.caller.clone());
            }
        }
        callers
    }

    /// Whether it has ended.
    pub(crate) fn is_over(&self) -> bool {
        self.link.is_over()
    }

    /// Whether it goes on, for other clients of the person's too.
    pub(crate) fn is_shared(&self) -> bool {
        !self.is_over() && !self.unshared.load(Ordering::Relaxed)
    }

    /// Whoever has it keeps it, and the next client starts another.
    pub(crate) fn share_no_more(&self) {
        self.unshared.store(true, Ordering::Relaxed);
    }

    /// Sends at the cap that it has now.
    pub(crate) fn cap(&self) {
        self.rate_caps.cap(&self.link);
    }

    /// Opens a stream of a client's to a mapping that the agent holds a grant for.
    pub(crate) fn open(
        &self,
        client: &Client,
        mapping: &MappingName,
    ) -> Result<(Stream, Arc<Use>), Error> {
        let its_use = Arc::new(Use {
            mapping: mapping.clone(),
            caller: client.caller(),
        });
        // It is known before the core may ask for a grant for it.
        let mut uses = self.uses.lock().unwrap_or_else(PoisonError::into_inner);
        uses.retain(|known| known.strong_count() > 0);
        uses.push(Arc::downgrade(&its_use));
        drop(uses);
        let stream = self.link.open(mapping.as_str()).map_err(not_taken)?;
        Ok((stream, its_use))
    }
}

impl fmt::Debug for Use {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Use").finish_non_exhaustive()
    }
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session").finish_non_exhaustive()
    }
}

impl Client {
    /// The session to a mapping's tunnel. If the client has none, it joins that of another
    /// client of the person's, or starts one, with a grant for the mapping.
    pub(crate) async fn session(&self, target: &Target) -> Result<Arc<Session>, Error> {
        let join = || {
            let (client, target) = (self.clone(), target.clone());
            async move {
                let joined = client.join(&target).await;
                joined.map_err(|why| (target.mapping, why))
            }
        };
        let goes_on = |session: &Arc<Session>| !session.is_over();
        loop {
            let sessions = &self.0.sessions;
            let joined = sessions.get(target.tunnel.clone(), goes_on, join).await;
            match joined.unwrap_or_else(|| Err((target.mapping.clone(), stopped()))) {
                Ok(session) => return Ok(session),
                // It is true of the mapping that somebody else wanted.
                Err((mapping, Error::NoSuchMapping(_))) if mapping != target.mapping => {}
                Err((_, why)) => return Err(why),
            }
        }
    }

    /// Starts a session, with a grant for a mapping. It is there once the agent has let
    /// the client in, and lasts while it is kept, or one of its streams.
    pub(crate) async fn start(
        &self,
        token: &AccessToken,
        target: &Target,
    ) -> Result<Arc<Session>, Error> {
        let version = VERSION.into();
        let (link, mut driver) = driver::session(Role::Client { version }, Settings::default());
        let request = SessionRequest {
            target: target.clone(),
            client_key: link.client_key().expect("a client's core has a key"),
            protocols: PROTOCOLS.to_vec(),
        };
        let started: StartedSession = self
            .call_with(token, Method::POST, "/sessions", Some(json!(request)))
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
        let session = Arc::new(Session {
            link,
            id: started.session,
            unshared: AtomicBool::new(false),
            rate_caps: RateCaps::default(),
            uses: Mutex::default(),
        });
        tokio::spawn(carry(driver, socket, Arc::downgrade(&session)));
        Ok(session)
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
async fn carry(mut driver: Driver, mut socket: WebSocket, session: Weak<Session>) {
    loop {
        match driver.next(Some(&mut socket)).await {
            Happened::Unused | Happened::Ended(_) => break,
            // A session goes on over another connection once there is something to ask
            // for one with.
            Happened::Reconnect => driver.handle(Input::Lost),
            Happened::Event(Event::GrantNeeded { mapping }) => {
                if let Some(session) = session.upgrade() {
                    tokio::spawn(async move { session.renew(&mapping).await });
                }
            }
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

pub(crate) fn stopped() -> Error {
    Error::SessionLost("the program stopped it".into())
}

fn unusable() -> Error {
    Error::BrokerUnreachable("the broker gave a grant that cannot be used".into())
}
