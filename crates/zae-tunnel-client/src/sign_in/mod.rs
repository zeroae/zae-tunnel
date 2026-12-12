//! Our own sign-in.

use std::{
    env, fmt,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, SystemTime},
};

use futures_util::{
    FutureExt,
    future::{BoxFuture, Shared},
};

mod callback;
mod discovery;
mod server;
mod store;
mod token;
mod wire;

use crate::{AccessToken, Error, broker::Broker, http::Http};
use callback::{Callback, SignedOut};
use server::{Server, Tokens};
use store::{Kept, Store, Taken, remove};
pub use zae_tunnel_native::CONFIRMING;

/// The environment variable that names the folder the command line keeps everything in,
/// its sign-ins among it, in place of its own.
pub const CONFIG_DIR: &str = "ZAE_TUNNEL_CONFIG_DIR";

/// The folder that the command line keeps everything in: the one [`CONFIG_DIR`] names,
/// when it is set and not empty, or else `zae-tunnel` in the user's local configuration
/// folder, which on Windows is the local profile's and does not leave the machine. `None`
/// where the system has no such folder. Its sign-ins are in the folder `sign-in` in it.
pub fn configuration_folder() -> Option<PathBuf> {
    match env::var_os(CONFIG_DIR).filter(|folder| !folder.is_empty()) {
        Some(folder) => Some(PathBuf::from(folder)),
        None => Some(dirs::config_local_dir()?.join("zae-tunnel")),
    }
}

/// The address of the command line's own client ID metadata document, its client id at an
/// issuer that takes such documents (spec #360, decision 56), published by #377. The
/// command line signs in and renews as it, through [`SignIn::with_client_document`], and
/// a program that renews the sign-ins the command line keeps names it too, as the Python
/// package and the Rust example in `examples/rust` do: an issuer renews a sign-in for the
/// client it was made for alone. [`SignIn::new`] names no client document: an application
/// with sign-ins of its own publishes its own document.
pub const COMMAND_LINE_CLIENT_DOCUMENT: &str = "https://zeroae.github.io/zae-tunnel/oauth/cli.json";

/// How long before it expires an access token is renewed.
const EARLY: Duration = Duration::from_secs(60);

/// How long a sign-out waits for the browser to come back from the sign-out page:
/// long enough to copy the address into a browser that did not open.
pub const BROWSER_PATIENCE: Duration = Duration::from_secs(120);

/// A person's sign-in to a broker: OAuth's authorization code grant with PKCE
/// (RFC 7636) and a loopback redirect (RFC 8252), from the broker's address alone. The
/// broker's document (RFC 9728, or a 0.1.x broker's own) names the one issuer whose tokens
/// it takes, and the issuer's own metadata says where to sign in. The requests to the
/// issuer are made through the MCP Rust SDK's `auth` (`rmcp`), behind this API.
///
/// The client id is the one the broker's operator registered for our clients, where the
/// broker names one, or else the address of the client's own client ID metadata document
/// ([`with_client_document`](SignIn::with_client_document)), where the issuer takes such
/// documents. With neither, a sign-in stops before a browser opens. It never registers a
/// client.
///
/// Its [`access_token`](SignIn::access_token) is the function that a
/// [`Client`](crate::Client) takes:
///
/// ```no_run
/// # async fn example() -> Result<(), zae_tunnel_client::Error> {
/// use zae_tunnel_client::{Client, SignIn};
///
/// let broker = "https://broker.example";
/// let sign_in = SignIn::new(broker, "/home/me/.config/my-app/sign-in")?;
/// sign_in.sign_in(|address| println!("Open {address}")).await?;
///
/// let client = Client::new(broker, move || {
///     let sign_in = sign_in.clone();
///     async move { sign_in.access_token().await }
/// })?;
/// # Ok(())
/// # }
/// ```
///
/// # What is kept
///
/// Only the refresh token is, with where it came from and the broker's
/// [addresses](SignIn::addresses), in one file for each broker: two brokers on one issuer
/// are two sign-ins. The file also holds the issuer's token endpoint, which a client of
/// release 0.1.x reads and this one does not, and a renewal keeps the members of the file
/// that only a later release writes. No access token is kept: one lives in the process for
/// as long as the token endpoint's `expires_in` says, or else its own `exp`.
/// On Unix the file and its folder are their user's alone from their creation; on
/// Windows they have the permissions of the folder they are in, so give one in the
/// local profile folder. A renewal and a sign-out send the refresh token only where
/// the sign-in got it, whatever the broker's metadata document says since.
///
/// A sign-out that is cut off in the instant between taking the file and removing it
/// leaves it in the folder under another name, its user's alone as it was. The next
/// sign-out, sign-in or call for a token while nobody is signed in to that broker
/// revokes its refresh token and removes it. One whose refresh token cannot be revoked
/// stays, until a sign-out removes it and says so.
///
/// # What is checked
///
/// A sign-in holds only when its access token names this broker's address as its
/// audience, and nothing else, and the issuer the broker names as its issuer. The sign-in
/// asks for every scope the broker lists, for the broker's URL as RFC 8707's `resource`.
/// So a token that another broker's sign-in gave is of no use here. A renewed token is
/// checked in the same way. Nothing else of the token is: not its signature, client,
/// `token_use`, scope or expiry, which the broker's side checks on each call. A renewal
/// that the issuer refuses with `invalid_grant` is [`Error::SignInNeeded`]; one that fails
/// in any other way keeps the sign-in, to be tried again, and is
/// [`Error::BrokerUnreachable`].
///
/// A clone is the same sign-in. Calls are made within a Tokio runtime with its I/O
/// and time enabled.
#[derive(Clone)]
pub struct SignIn(Arc<Inner>);

struct Inner {
    broker: Broker,
    /// The address of this client's own client ID metadata document, where it has one.
    client_document: Option<String>,
    http: Http,
    store: Store,
    /// Locked through a change of what is kept, so that what is held goes with it.
    held: Mutex<Held>,
    /// Locked by a renewal from the last look at what is kept until the refresh token it
    /// got is kept or revoked. Holds why one may still hold that could not be.
    renewing: tokio::sync::Mutex<Option<Error>>,
}

/// The access token as this process holds it.
enum Held {
    None,
    Token(Token),
    /// A renewal, which every caller waits for.
    Renewal(Renewal),
}

#[derive(Clone)]
struct Token {
    access: AccessToken,
    expires: SystemTime,
}

type Renewal = Shared<BoxFuture<'static, Result<Token, Error>>>;

impl SignIn {
    /// A sign-in to the broker at `broker`, kept in `folder`, which is for sign-ins
    /// alone.
    pub fn new(broker: &str, folder: impl Into<PathBuf>) -> Result<SignIn, Error> {
        SignIn::make(broker, folder.into(), None)
    }

    /// The same, for a client that names itself at an issuer by the `https` address of its
    /// own client ID metadata document.
    pub fn with_client_document(
        broker: &str,
        folder: impl Into<PathBuf>,
        client_document: &str,
    ) -> Result<SignIn, Error> {
        SignIn::make(broker, folder.into(), Some(client_document.to_owned()))
    }

    fn make(
        broker: &str,
        folder: PathBuf,
        client_document: Option<String>,
    ) -> Result<SignIn, Error> {
        let broker = Broker::parse(broker)?;
        Ok(SignIn(Arc::new(Inner {
            client_document,
            http: Http::new()?,
            store: Store::new(folder, &broker),
            held: Mutex::new(Held::None),
            renewing: tokio::sync::Mutex::new(None),
            broker,
        })))
    }

    /// Signs a person in. `open` is called once, with the address to open in their
    /// browser, and must not wait for them: the browser comes back to this process,
    /// and then the call returns.
    ///
    /// Until the browser comes back the call waits. Dropped, it listens no more.
    ///
    /// The refresh token of a sign-in that this one takes the place of is revoked, where
    /// it came from, once the new one is kept. When that fails, the old one holds until
    /// it expires, and the new sign-in holds all the same.
    pub async fn sign_in(&self, open: impl FnOnce(&str)) -> Result<(), Error> {
        let inner = &*self.0;
        let mut server = inner.read().await?;
        let callback = Callback::listen()
            .await
            .map_err(|error| Error::SignInNeeded(format!("no port to come back to: {error}")))?;
        let redirect = callback.redirect().clone();
        let (address, state) = server.authorize(&redirect).await?;
        open(address.as_str());
        // While the person signs in.
        let confirmed = server.confirm(&inner.http);
        let (answer, ()) = tokio::join!(callback.answer(&state), confirmed);
        let (code, iss) = answer?;
        let tokens = server.exchange(&code, &state, iss.as_deref()).await?;
        let Some(refresh_token) = tokens.refresh.clone() else {
            return Err(server.no_refresh_token());
        };
        let kept = server.kept(refresh_token);
        let checked = server.check(&tokens);
        let put = match checked {
            Ok(()) => inner.put(&kept, tokens).await,
            Err(error) => Err(error),
        };
        let old = match put {
            Ok(old) => old,
            Err(error) => {
                // There is no file to sign out with, so nobody else will revoke it.
                let _ = server.revoke(&inner.http, &kept.refresh_token).await;
                return Err(error);
            }
        };
        if let Some(old) = old
            && old.refresh_token != kept.refresh_token
            && server.gave(&old)
        {
            let _ = server.revoke(&inner.http, &old.refresh_token).await;
        }
        inner.clear().await;
        Ok(())
    }

    /// Every address of the broker, as its metadata document said them when the sign-in
    /// last read it, the one it was made through among them: the broker is the same one
    /// under each (ADR 0006, decision 2). Only an address whose own metadata document
    /// lists the one the sign-in was made through is kept: any broker can say that any
    /// address is its own. None while nobody is signed in, and none where the broker
    /// named none.
    pub fn addresses(&self) -> Result<Vec<String>, Error> {
        let kept = self.0.store.read()?;
        Ok(kept.map(|kept| kept.addresses).unwrap_or_default())
    }

    /// A current access token: the one held, or a renewed one when that is about to
    /// expire. Callers at the same time share one renewal. Nobody is asked anything.
    pub async fn access_token(&self) -> Result<AccessToken, Error> {
        Ok(self.token().await?.access)
    }

    /// A current access token, as [`access_token`](SignIn::access_token) gives it, and
    /// when it expires: when the token endpoint's `expires_in` said, counted from its
    /// answer, or else at the token's own `exp`. Where neither said, or said what makes no
    /// sense, it is when the token was given, and the next call renews it.
    pub async fn access_token_and_expiry(&self) -> Result<(AccessToken, SystemTime), Error> {
        let Token { access, expires } = self.token().await?;
        Ok((access, expires))
    }

    async fn token(&self) -> Result<Token, Error> {
        let renewal = {
            let mut held = self.0.held();
            match &*held {
                Held::Token(token) if SystemTime::now() < token.renews() => {
                    return Ok(token.clone());
                }
                Held::Renewal(renewal) if renewal.peek().is_none() => renewal.clone(),
                _ => {
                    let renewal = self.renewal();
                    *held = Held::Renewal(renewal.clone());
                    renewal
                }
            }
        };
        renewal.await
    }

    /// Signs out on this machine: removes the file, forgets the access token and
    /// revokes the refresh token (RFC 7009) at the issuer, where its metadata lists a
    /// `revocation_endpoint`. Then, where the broker lists addresses that a sign-out may
    /// come back to, it ends the issuer's own sign-in in the browser, so that the next
    /// sign-in there asks the person again: `open` is called once, with the address of
    /// the issuer's sign-out page to open in their browser, and must not wait for them.
    /// The sign-out page sends the browser back to this process. The person's sign-ins on
    /// other machines and in other browsers hold.
    ///
    /// The file is removed first, whatever becomes of the revocation and of the
    /// browser. A revocation that failed is [`Error::SignOutIncomplete`], and so is a
    /// file that cannot be removed, and a browser that did not come back within two
    /// minutes, or could not be sent: then its session may still hold. An access token
    /// that a program or the broker was given already is taken until it expires.
    ///
    /// A renewal under way may get a new refresh token after the file is gone, and then
    /// revokes it. The call waits for one of this sign-in's, and says when that failed.
    /// Another program's renewal says it to whoever asked that program for a token.
    ///
    /// An issuer with no revocation endpoint, and a broker that lists nowhere to come
    /// back to, are taken as they are, and the sign-out is complete:
    /// [`sign_out_with`](SignIn::sign_out_with) says so.
    pub async fn sign_out(&self, open: impl FnOnce(&str)) -> Result<(), Error> {
        self.sign_out_with(open, |_| ()).await
    }

    /// Signs out as [`sign_out`](SignIn::sign_out) does, and calls `note` once with each
    /// thing it left as it is without failing (spec #360, decision 10): a refresh token
    /// that the issuer has no endpoint to revoke, which holds until it expires, and the
    /// browser's sign-in, where the broker lists nowhere for a sign-out to come back to.
    pub async fn sign_out_with(
        &self,
        open: impl FnOnce(&str),
        mut note: impl FnMut(&str),
    ) -> Result<(), Error> {
        let inner = &*self.0;
        let (taken, unlisted) = {
            let mut held = inner.held();
            *held = Held::None;
            let abandoned = inner.store.abandoned();
            let unlisted = abandoned.as_ref().err().map(ToString::to_string);
            let abandoned = abandoned.unwrap_or_default();
            let mut taken: Vec<_> = abandoned.iter().map(|it| inner.store.take_at(it)).collect();
            taken.push(inner.store.take());
            (taken, unlisted)
        };
        let signed_in = taken
            .last()
            .and_then(|it| it.kept.as_ref().ok().cloned().flatten());
        // Read once, so that a broker that does not answer is waited for once.
        let server = inner.read().await;
        let late = async { inner.renewing.lock().await.take() };
        let ((reasons, unrevoked), late) = tokio::join!(inner.revoke_all(taken, &server), late);
        let mut reasons = reasons;
        reasons.extend(unlisted.map(|why| format!("the sign-ins cannot be listed: {why}")));
        reasons.extend(late.map(|error| may_still_hold(&error)));
        if let (true, Ok(server)) = (unrevoked, &server) {
            note(&format!(
                "{} lists no revocation_endpoint, so the refresh token was not revoked: it \
                 holds until it expires",
                server.issuer()
            ));
        }
        let browser = inner
            .sign_out_of_browser(&server, signed_in.as_ref(), open)
            .await;
        match browser {
            Ok(None) => {}
            Ok(Some(left)) => note(&left),
            Err(why) => reasons.push(format!("the browser's sign-in may still hold: {why}")),
        }
        if reasons.is_empty() {
            return Ok(());
        }
        Err(Error::SignOutIncomplete(reasons.join("; ")))
    }
}

impl SignIn {
    /// Starts a renewal. It goes on when its callers give up, because the refresh
    /// token it uses may hold only once.
    fn renewal(&self) -> Renewal {
        let inner = Arc::clone(&self.0);
        let task = tokio::spawn(async move {
            let renewed = inner.renew().await;
            let mut held = inner.held();
            if renewed.is_err() && matches!(*held, Held::Renewal(_)) {
                *held = Held::None;
            }
            renewed
        });
        let stopped = || Err(Error::BrokerUnreachable("the renewal was stopped".into()));
        async move { task.await.unwrap_or_else(|_| stopped()) }
            .boxed()
            .shared()
    }
}

impl Inner {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keeps a sign-in in place of the one it came from, and says whether that one
    /// was still there.
    fn replace(&self, old: &Kept, new: &Kept) -> Result<bool, Error> {
        let _held = self.held();
        self.store.replace(old, new)
    }

    /// Keeps a sign-in, holds its access token, and says which it took the place of. A
    /// renewal of that one under way ends first, so that what it got is what is said.
    async fn put(&self, kept: &Kept, tokens: Tokens) -> Result<Option<Kept>, Error> {
        let _renewing = self.renewing.lock().await;
        let mut held = self.held();
        // What cannot be read is no sign-in, and there is nothing in it to revoke.
        let old = self.store.read().unwrap_or(None);
        self.store.write(kept)?;
        *held = Held::Token(tokens.into());
        Ok(old)
    }

    /// Reads how to sign in to the broker, as it and its issuer say now.
    async fn read(&self) -> Result<Server, Error> {
        Server::read(&self.http, &self.broker, self.client_document.as_deref()).await
    }

    /// Finishes each sign-out that was cut off. One that cannot be finished stays, for a
    /// later run or for a sign-out, which says it. One whose issuer has no revocation
    /// endpoint is finished by its removal.
    async fn clear(&self) {
        for file in self.store.abandoned().unwrap_or_default() {
            if let Ok(Some(kept)) = self.store.read_at(&file)
                && self.revoke(&kept).await.is_ok()
            {
                let _ = remove(&file);
            }
        }
    }

    /// Ends the issuer's sign-in in the browser, where the broker lists addresses to come
    /// back to, and says why it could not, or that it left it as it is. The sign-in is the
    /// issuer's that the sign-in came from, when there was one.
    async fn sign_out_of_browser(
        &self,
        server: &Result<Server, Error>,
        signed_in: Option<&Kept>,
        open: impl FnOnce(&str),
    ) -> Result<Option<String>, String> {
        let server = match signed_in {
            Some(kept) => came_from(server, kept),
            None => server.as_ref().map_err(Clone::clone),
        };
        let server = server.map_err(|error| error.to_string())?;
        if server.signed_out().is_empty() {
            return Ok(Some(format!(
                "{} lists no address for a sign-out to come back to, so the browser's sign-in \
                 at {} was left as it is",
                self.broker.as_str(),
                server.issuer()
            )));
        }
        let Some(back) = SignedOut::listen(server.signed_out()).await else {
            return Err("no port to come back to is free".into());
        };
        let address = server
            .logout(back.address())
            .map_err(|error| error.to_string())?;
        open(address.as_str());
        let came_back = tokio::time::timeout(BROWSER_PATIENCE, back.back()).await;
        came_back.map(|()| None).map_err(|_| {
            let minutes = BROWSER_PATIENCE.as_secs() / 60;
            format!("the browser did not come back within {minutes} minutes")
        })
    }

    /// Revokes the refresh token of each sign-in that was taken away, and says what
    /// could not be done, and whether one was left for want of a revocation endpoint.
    async fn revoke_all(
        &self,
        taken: Vec<Taken>,
        server: &Result<Server, Error>,
    ) -> (Vec<String>, bool) {
        let (mut reasons, mut unrevoked) = (Vec::new(), false);
        for Taken { kept, removed } in taken {
            let removed = removed.err();
            reasons.extend(removed.map(|error| format!("the sign-in cannot be removed: {error}")));
            let revoked = match kept {
                Ok(Some(kept)) => match came_from(server, &kept) {
                    Ok(server) => server.revoke(&self.http, &kept.refresh_token).await,
                    Err(error) => Err(error),
                },
                Ok(None) => Ok(true),
                Err(error) => Err(error),
            };
            unrevoked |= matches!(revoked, Ok(false));
            reasons.extend(revoked.err().map(|error| may_still_hold(&error)));
        }
        (reasons, unrevoked)
    }

    /// The authorization server, when it is the one the sign-in came from.
    async fn server(&self, kept: &Kept) -> Result<Server, Error> {
        let server = self.read().await;
        came_from(&server, kept)?;
        server
    }

    /// Revokes the refresh token that was kept, where the issuer has an endpoint for it.
    async fn revoke(&self, kept: &Kept) -> Result<bool, Error> {
        let server = self.server(kept).await?;
        server.revoke(&self.http, &kept.refresh_token).await
    }

    /// Gets a new access token for the refresh token that is kept, and holds it.
    async fn renew(&self) -> Result<Token, Error> {
        loop {
            let broker = self.broker.as_str();
            let Some(kept) = self.store.read()? else {
                self.clear().await;
                return Err(Error::SignInNeeded(format!("not signed in to {broker}")));
            };
            let mut server = self.server(&kept).await?;
            server.confirm(&self.http).await;
            let mut renewing = self.renewing.lock().await;
            if self.store.read()?.as_ref() != Some(&kept) {
                continue;
            }
            let renewed = server.refresh(&self.http, kept.refresh_token.clone()).await;
            match renewed {
                Ok(tokens) => {
                    let token = tokens.refresh.clone();
                    let token = token.unwrap_or_else(|| kept.refresh_token.clone());
                    let new = server.renewed(kept.unread.clone(), token);
                    // Kept before the check, which can fail when the old one no longer
                    // holds.
                    let replaced = self.replace(&kept, &new);
                    if let Ok(true) = replaced {
                        // It is in the file, where a sign-out finds it.
                        drop(renewing);
                        let checked = server.check(&tokens);
                        let mut held = self.held();
                        if self.store.read()?.as_ref() == Some(&new) {
                            checked?;
                            let token = Token::from(tokens);
                            *held = Held::Token(token.clone());
                            return Ok(token);
                        }
                    } else if let Some(unkept) = tokens.refresh
                        && (replaced.is_err() || matches!(self.store.read(), Ok(None)))
                    {
                        // Signed out in the meantime, or not to be kept, so nobody else
                        // will revoke it.
                        if let Err(error) = server.revoke(&self.http, &unkept).await {
                            let reason = may_still_hold(&error);
                            *renewing = Some(error);
                            replaced?;
                            return Err(Error::SignInNeeded(format!(
                                "not signed in to {broker}, and {reason}"
                            )));
                        }
                    }
                    replaced?;
                }
                Err(Error::SignInNeeded(reason)) => {
                    if self.store.read()?.as_ref() == Some(&kept) {
                        return Err(Error::SignInNeeded(reason));
                    }
                }
                Err(error) => {
                    if matches!(self.store.read(), Ok(None)) {
                        // Signed out in the meantime, and the server may have given a
                        // new one that was not read.
                        *renewing = Some(error.clone());
                    }
                    return Err(error);
                }
            }
            // What is kept is not what this renewal began with: another process
            // renewed it, signed in or signed out.
        }
    }
}

/// The authorization server that was read, when it is the one the sign-in came from.
fn came_from<'a>(server: &'a Result<Server, Error>, kept: &Kept) -> Result<&'a Server, Error> {
    let server = server.as_ref().map_err(Clone::clone)?;
    if !server.gave(kept) {
        return Err(Error::SignInNeeded(
            "the broker's sign-in is another one now".into(),
        ));
    }
    Ok(server)
}

/// What is said of a refresh token that is not known to be revoked.
fn may_still_hold(error: &Error) -> String {
    format!("the refresh token may still hold: {error}")
}

impl From<Tokens> for Token {
    fn from(tokens: Tokens) -> Token {
        Token {
            access: tokens.access,
            expires: tokens.expires,
        }
    }
}

impl Token {
    /// When the token is renewed, a while before it expires.
    fn renews(&self) -> SystemTime {
        self.expires - EARLY
    }
}

impl fmt::Debug for SignIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignIn")
            .field("broker", &self.0.broker.as_str())
            .finish_non_exhaustive()
    }
}
