//! The session to a tunnel, which all streams to its services share.

use std::{
    fmt,
    sync::{
        Arc, Mutex, PoisonError, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use ::http::{Method, Request, StatusCode};
use serde_json::json;
use tokio::time::timeout;
use zae_tunnel_core::{
    UnixMillis, WrongClock,
    grant::{Grant, Refusal},
    session,
    tunnel::{self, CallError, Event, Input, PROTOCOLS, Role, Settings},
};
use zae_tunnel_native::{
    Connection, NotReopened, Reopened, WebSocket, ask_for_websocket,
    driver::{self, Driver, GrantError, Happened, Link, Stream},
};
use zae_tunnel_types::{
    FurtherGrant, GrantRequest, KnownSession, ResumedSession, ServiceName, SessionId,
    SessionRequest, StartedSession, Target,
};

use crate::{
    AccessToken, Client, Encryption, Error,
    backoff::Turn,
    caller::Caller,
    error::words,
    kept::{Alive, Kept, Life, Using},
    rate::RateCaps,
    shared::person_of,
};

/// What the core's `upstream/aws-client/version.txt` pins, which a build reads: the
/// version of AWS's client that this one was last checked against, and reports as its own.
const VERSION: &str = zae_tunnel_core::AWS_CLIENT_VERSION;

/// How long the broker may take to end a session.
const TERMINATING: Duration = Duration::from_secs(5);

/// A session that is open. It lasts while it is kept, or one of its streams.
pub(crate) struct Session {
    link: Link,
    /// What the broker calls it.
    id: SessionId,
    encryption: Encryption,
    /// No other client is to have it from now on.
    unshared: AtomicBool,
    life: Arc<Life>,
    pub(crate) rate_caps: RateCaps,
    uses: Mutex<Vec<Weak<Use>>>,
}

/// What a stream uses a session for, as long as a program has the stream.
pub(crate) struct Use {
    service: ServiceName,
    /// Who opened it, and calls the broker for it.
    caller: Arc<Caller>,
    /// Who else may call the broker for the session.
    life: Arc<Life>,
}

impl Drop for Use {
    fn drop(&mut self) {
        self.life.let_go_by(&self.caller);
    }
}

impl Session {
    /// Has the agent hold a grant for a service.
    pub(crate) async fn granted(
        self: &Arc<Session>,
        client: &Client,
        service: &ServiceName,
    ) -> Result<(), Error> {
        let held = || self.link.holds_grant(service.as_str());
        if held() {
            return Ok(());
        }
        let ask = || {
            let (session, client, service) = (self.clone(), client.clone(), service.clone());
            async move {
                let token = client.access_token().await?;
                session.ask(&client, &token, service).await
            }
        };
        let key = (self.id.clone(), service.clone());
        let granted = client.0.grants.get(key, |()| held(), ask).await;
        granted.unwrap_or_else(|| Err(stopped()))
    }

    /// Asks the broker for a further grant, and gives it to the agent, unless that holds
    /// one for the service.
    pub(crate) async fn ask(
        &self,
        client: &Client,
        token: &AccessToken,
        service: ServiceName,
    ) -> Result<(), Error> {
        let grant = self.fetch(&client.0.caller, token, &service).await?;
        if self.link.holds_grant(service.as_str()) {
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
        caller: &Caller,
        token: &AccessToken,
        service: &ServiceName,
    ) -> Result<String, Error> {
        let request = GrantRequest {
            session: self.id.clone(),
            service: service.clone(),
        };
        let FurtherGrant { grant } = caller
            .call_with(token, Method::POST, "/grants", Some(json!(request)))
            .await?;
        Ok(grant)
    }

    /// Gives the agent a fresh grant for a service, where one of those who have a stream to
    /// it gets one. Where none does, the core asks again.
    async fn renew(&self, service: &str) {
        for caller in self.callers(service) {
            let fetched = async {
                let token = caller.access_token().await?;
                let service = service.parse().map_err(|_| stopped())?;
                self.fetch(&caller, &token, &service).await
            };
            if let Ok(grant) = fetched.await {
                // Its answer is the core's to act on.
                let _ = self.link.further_grant(&grant).await;
                return;
            }
        }
    }

    /// Those who have a stream to a service, each once.
    fn callers(&self, service: &str) -> Vec<Arc<Caller>> {
        let mut callers: Vec<Arc<Caller>> = Vec::new();
        for its_use in self
            .uses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
        {
            let Some(its_use) = its_use.upgrade() else {
                continue;
            };
            let known = |it: &Arc<Caller>| Arc::ptr_eq(it, &its_use.caller);
            if its_use.service.as_str() == service && !callers.iter().any(known) {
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

    pub(crate) fn encryption(&self) -> &Encryption {
        &self.encryption
    }

    pub(crate) fn life(&self) -> &Arc<Life> {
        &self.life
    }

    /// Ends it at once, whoever uses it.
    pub(crate) fn close(&self) {
        self.link.close();
    }

    /// Sends at the cap that it has now.
    pub(crate) fn cap(&self) {
        self.rate_caps.cap(&self.link);
    }

    /// Opens a stream of a client's to a service that the agent holds a grant for.
    pub(crate) fn open(
        &self,
        client: &Client,
        service: &ServiceName,
    ) -> Result<(Stream, Arc<Use>), Error> {
        let caller = &client.0.caller;
        self.life.held_by(caller);
        let its_use = Arc::new(Use {
            service: service.clone(),
            caller: caller.clone(),
            life: self.life.clone(),
        });
        // It is known before the core may ask for a grant for it.
        let mut uses = self.uses.lock().unwrap_or_else(PoisonError::into_inner);
        uses.retain(|known| known.strong_count() > 0);
        uses.push(Arc::downgrade(&its_use));
        drop(uses);
        let stream = self.link.open(service.as_str()).map_err(not_taken)?;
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
    /// The session to a service's tunnel. If the client has none, it joins that of another
    /// client of the person's, or starts one, with a grant for the service.
    pub(crate) async fn session(&self, target: &Target) -> Result<Using, Error> {
        let join = || {
            let (client, target) = (self.clone(), target.clone());
            let starting = self.starting();
            async move {
                let _starting = starting;
                let joined = client.join(&target).await;
                let kept = joined.map(|session| client.keep(session));
                kept.map_err(|why| (target.service, why))
            }
        };
        let goes_on = |kept: &Arc<Kept>| kept.goes_on();
        loop {
            if self.is_closed() {
                return Err(closed());
            }
            let sessions = &self.0.sessions;
            let joined = sessions.get(target.tunnel.clone(), goes_on, join).await;
            match joined.unwrap_or_else(|| Err((target.service.clone(), stopped()))) {
                Ok(kept) => {
                    if let Some(using) = kept.using() {
                        return Ok(using);
                    }
                }
                // It is true of the service that somebody else wanted.
                Err((service, Error::NoSuchService(_))) if service != target.service => {}
                Err((_, why)) => return Err(why),
            }
        }
    }

    /// Starts a session, with a grant for a service, when its turn has come. It is there
    /// once the agent has let the client in, and lasts while it is kept, or one of its
    /// streams.
    pub(crate) async fn start(
        &self,
        token: AccessToken,
        target: &Target,
        turn: &Turn,
    ) -> Result<Arc<Session>, Error> {
        // A clock that is refused waits for no turn, since the wait is timed by that clock,
        // and nothing is asked of the broker, so nothing is started or paid for.
        clock().map_err(|wrong| Error::SessionLost(wrong.to_string()))?;
        let waited = tokio::select! {
            waited = turn.come() => waited,
            () = self.closed() => return Err(closed()),
        };
        let token = match waited {
            false => token,
            // The one before may have run out, and somebody else signed in.
            true => {
                let current = self.access_token().await?;
                if person_of(&current) != person_of(&token) {
                    return Err(Error::SignInNeeded("another person signed in".into()));
                }
                current
            }
        };
        let version = VERSION.into();
        let (link, driver) = driver::session(Role::Client { version }, Settings::default());
        let request = SessionRequest {
            target: target.clone(),
            client_key: link.client_key().expect("a client's core has a key"),
            protocols: PROTOCOLS.to_vec(),
        };
        let opened = self.open_session(&token, request, driver).await;
        match &opened {
            Ok(_) => turn.opened(),
            // Nothing was started, for a reason that is not the tunnel's.
            Err(Error::SignInNeeded(_) | Error::NoSuchService(_)) => {}
            Err(_) => turn.ended(),
        }
        let (id, encryption, driver, socket) = opened?;
        let life = Life::new(self.0.caller.clone());
        let session = Arc::new(Session {
            link,
            id: id.clone(),
            encryption,
            unshared: AtomicBool::new(false),
            life: life.clone(),
            rate_caps: RateCaps::default(),
            uses: Mutex::default(),
        });
        let carried = Carried {
            id,
            session: Arc::downgrade(&session),
            gone: AtomicBool::new(false),
            turn: turn.clone(),
            alive: Alive(life),
        };
        tokio::spawn(carried.run(driver, socket));
        Ok(session)
    }

    /// Has the broker start a session, and the agent let the client in.
    async fn open_session(
        &self,
        token: &AccessToken,
        request: SessionRequest,
        mut driver: Driver,
    ) -> Result<(SessionId, Encryption, Driver, WebSocket), Error> {
        let caller = &self.0.caller;
        let request = Some(json!(request));
        let started: StartedSession = caller
            .call_with(token, Method::POST, "/sessions", request)
            .await?;
        driver.handle(Input::Grant {
            grant: &started.grant,
            tunnel_key: started.tunnel_key,
        });
        let let_in = async {
            let mut socket = caller.open_stream(&started.stream_url).await?;
            driver.handle(Input::Connected {
                token: &started.token,
            });
            loop {
                match driver.next(Some(&mut socket)).await {
                    Happened::Event(Event::Open { .. }) => return Ok(socket),
                    Happened::Reconnect => {
                        let why = "the connection closed before the agent answered";
                        return Err(Error::SessionLost(why.into()));
                    }
                    Happened::Ended(error) => return Err(ended(error)),
                    Happened::Event(_) | Happened::Opened { .. } | Happened::Unused => {}
                }
            }
        };
        let opened = tokio::select! {
            opened = let_in => opened,
            () = self.closed() => Err(closed()),
        };
        match opened {
            Ok(socket) => {
                // The core built its handshake for the protocol that the grant names, as it
                // read it, and the agent let the client in with it.
                let read = Grant::read_unchecked(&started.grant);
                let protocol = read.map(|grant| grant.protocol).ok_or_else(unusable)?;
                Ok((started.session, Encryption::new(protocol), driver, socket))
            }
            Err(error) => {
                // Where this fails, its agent, where it holds the session's channel, ends it
                // once no client is heard for its `away`, and tells AWS
                // (`docs/research/2026-12-04-aws-session-behaviour.md`, fact 1): AWS does not
                // end one that nothing crosses (fact 8).
                let _ = caller.terminate(&started.session).await;
                Err(error)
            }
        }
    }
}

impl Caller {
    /// Has the broker end a session, as far as that can be done.
    async fn terminate(&self, session: &SessionId) -> Result<(), Error> {
        let request = KnownSession {
            session: session.clone(),
        };
        let request = Some(json!(request));
        let terminated = self.call::<KnownSession>(Method::POST, "/terminate", request);
        match timeout(TERMINATING, terminated).await {
            Ok(terminated) => terminated.map(drop),
            Err(_) => Err(Error::BrokerUnreachable("it did not answer in time".into())),
        }
    }

    /// Opens the WebSocket at a session's stream address.
    async fn open_stream(&self, stream_url: &str) -> Result<WebSocket, Error> {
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

/// What carries a session. It calls the broker as a client that holds the session, or
/// held it last.
struct Carried {
    id: SessionId,
    session: Weak<Session>,
    /// The broker says that the person does not have it.
    gone: AtomicBool,
    turn: Turn,
    alive: Alive,
}

impl Carried {
    /// Carries the session until nobody uses it, it is closed or it is gone, and has the
    /// broker end it.
    async fn run(self, mut driver: Driver, socket: WebSocket) {
        let mut connection = Connection::new(socket, |away| self.resume(away));
        loop {
            match connection.next(&mut driver).await {
                Happened::Unused => driver.close(),
                Happened::Ended(_) => break,
                Happened::Event(Event::GrantNeeded { service }) => {
                    if let Some(session) = self.session.upgrade() {
                        tokio::spawn(async move { session.renew(&service).await });
                    }
                }
                Happened::Event(_) | Happened::Opened { .. } | Happened::Reconnect => {}
            }
        }
        drop(driver);
        self.turn.ended();
        let goodbye = async {
            if let Some(socket) = connection.into_socket() {
                socket.close().await;
            }
        };
        // Where no client can have it ended, its agent, where it holds the session's channel,
        // ends it once no client is heard for its `away`, and tells AWS
        // (`docs/research/2026-12-04-aws-session-behaviour.md`, fact 1): AWS does not end one
        // that nothing crosses (fact 8).
        let end = async {
            if self.gone.load(Ordering::Relaxed) {
                return;
            }
            for caller in self.alive.0.callers() {
                // Another client's sign-in may hold where this one's does not. What else
                // the broker answers it would answer each, and one that ended is ended.
                let terminated = caller.terminate(&self.id).await;
                if !matches!(terminated, Err(Error::SignInNeeded(_))) {
                    return;
                }
            }
        };
        tokio::join!(goodbye, end);
        drop(self.alive);
    }

    /// Opens another connection of the session, unless the agent has not been heard for so
    /// long that it has ended the session.
    async fn resume(&self, away: bool) -> Reopened {
        if away {
            return Err(NotReopened::Gone);
        }
        let request = KnownSession {
            session: self.id.clone(),
        };
        let request = Some(json!(request));
        let mut gone = false;
        for caller in self.alive.0.callers() {
            let resumed = caller.call(Method::POST, "/resume", request.clone()).await;
            let ResumedSession { stream_url, token } = match resumed {
                Ok(resumed) => resumed,
                // The broker does not have it, as the person's of this client's token.
                Err(Error::SessionLost(_)) => {
                    gone = true;
                    continue;
                }
                // Another client's token may hold where this one's does not now; this one
                // may hold later, as one that ran out while the app gets another.
                Err(Error::SignInNeeded(_)) => continue,
                // What else the broker answers it would answer each. The agent keeps the
                // session until the core's `away`.
                Err(_) => return Err(NotReopened::NotNow),
            };
            let socket = caller.open_stream(&stream_url).await;
            return socket
                .map(|socket| (socket, token))
                .map_err(|_| NotReopened::NotNow);
        }
        if gone {
            self.gone.store(true, Ordering::Relaxed);
            return Err(NotReopened::Gone);
        }
        Err(NotReopened::NotNow)
    }
}

/// Why the agent did not let the client in.
fn ended(error: tunnel::Error) -> Error {
    match error {
        tunnel::Error::Refused(reason) => Error::Refused(reason),
        // AWS takes a session for a device that has just gone, and no agent is there.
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

/// The system clock, as [`driver::clock`] reads it, where a session is started.
///
/// A test of this crate's own can have it read wrong, on its own thread. Nothing else can:
/// that is compiled into those tests alone, and nothing of the crate's surface takes a
/// clock, since what the clock reads decides whether a grant still holds (security review,
/// docs/research/2026-12-08-security-review-before-the-first-release.md, findings 7 and 8).
fn clock() -> Result<UnixMillis, WrongClock> {
    #[cfg(test)]
    if let Some(wrong) = tests::WRONG_CLOCK.with_borrow(Clone::clone) {
        return Err(wrong);
    }
    driver::clock()
}

pub(crate) fn closed() -> Error {
    Error::SessionLost("the client is closed".into())
}

pub(crate) fn stopped() -> Error {
    Error::SessionLost("the program stopped it".into())
}

fn unusable() -> Error {
    Error::BrokerUnreachable("the broker gave a grant that cannot be used".into())
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, time::Duration};

    use serde_json::json;
    use tokio::time::timeout;
    use zae_tunnel_core::{WrongClock, backoff::FIRST};

    use crate::{AccessToken, Client, Error, stand_in::Deployment};

    thread_local! {
        /// What the system clock reads where it is wrong, on this test's thread.
        pub(super) static WRONG_CLOCK: RefCell<Option<WrongClock>> = const { RefCell::new(None) };
    }

    /// A client whose system clock reads a time before the earliest one fails to start a
    /// session, by the clock's name, and before it waits for its turn: so nothing is asked
    /// of the broker for it, and nothing is started or paid for (#250).
    #[tokio::test]
    async fn a_client_whose_clock_reads_before_the_earliest_time_starts_no_session_and_waits_for_no_turn()
     {
        let deployment = Deployment::start().await;
        deployment.state().access_tokens.push("the-token".into());
        let offline = json!({"error": "tunnel_offline", "message": "why"}).to_string();
        let offline = (409, "application/json", offline);
        deployment.state().answers.insert("/sessions", offline);
        let token = || async { Ok(AccessToken::new("the-token")) };
        let client = Client::new(&deployment.url, token).unwrap();
        let sessions_asked = || {
            let state = deployment.state();
            state
                .asked
                .iter()
                .filter(|path| *path == "/sessions")
                .count()
        };
        let wrong = WrongClock::new("the system clock", "-1000 ms since 1970");
        let refused = Error::SessionLost(wrong.to_string());

        WRONG_CLOCK.set(Some(wrong.clone()));
        let error = client.connect("home", "web").await.unwrap_err();
        assert_eq!(error, refused);
        assert!(
            error
                .to_string()
                .contains("the system clock reads -1000 ms since 1970"),
            "{error}"
        );
        assert_eq!(sessions_asked(), 0);

        // With a clock that is right, a session that could not be started makes the next
        // one wait its turn: no sooner than the first wait after one that failed.
        WRONG_CLOCK.set(None);
        let error = client.connect("home", "web").await.unwrap_err();
        assert_eq!(error, Error::TunnelOffline("why".into()));
        WRONG_CLOCK.set(Some(wrong));
        let before_the_turn = Duration::from_millis(FIRST) / 2;
        let connected = timeout(before_the_turn, client.connect("home", "web")).await;
        let error = connected.expect("it waits for its turn").unwrap_err();
        assert_eq!(error, refused);
        assert_eq!(sessions_asked(), 1);
    }
}
