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
mod server;
mod store;

use crate::{
    AccessToken, Error,
    broker::Broker,
    http::{Http, Unreachable},
};
use callback::{Callback, SignedOut};
use oauth2::{AsyncHttpClient, HttpRequest, HttpResponse};
use server::{Server, Tokens};
use store::{Kept, Store, Taken, remove};
pub use zae_tunnel_native::CONFIRMING;

/// The environment variable that names the folder the command line keeps everything in,
/// its sign-ins among it, in place of its own.
pub const CONFIG_DIR: &str = "ZAE_TUNNEL_CONFIG_DIR";

/// The authentication method a broker advertised and accepted at login.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LoginMethod {
    Browser,
    Iam,
}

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

/// How long before it expires an access token is renewed.
const EARLY: Duration = Duration::from_secs(60);

/// How long a sign-out waits for the browser to come back from the sign-out page:
/// long enough to copy the address into a browser that did not open.
pub const BROWSER_PATIENCE: Duration = Duration::from_secs(120);

/// A person's sign-in to a broker: OAuth's authorization code grant with PKCE
/// (RFC 7636) and a loopback redirect (RFC 8252).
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
/// [addresses](SignIn::addresses), in one file for each broker.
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
/// Entra sign-in requests the delegated permission derived from this broker origin.
/// Microsoft's signature binds that permission to the API, tenant and public client.
/// Entra logout forgets the local tokens. The Microsoft browser session can continue.
///
/// For the other browser flows, a sign-in holds only when the issuer's keys verify its access token, and the
/// token is for our client and for this broker alone, and carries our scope. The
/// sign-in asks for the broker's URL as RFC 8707's `resource`, and the token names it
/// as its audience. So one that another deployment's sign-in gave for this broker is
/// of no use there. The broker checks the same on each call; here it makes a
/// deployment that does not fit together fail at the sign-in and say why. A renewed
/// token is checked in the same way.
///
/// A clone is the same sign-in. Calls are made within a Tokio runtime with its I/O
/// and time enabled.
#[derive(Clone)]
pub struct SignIn(Arc<Inner>);

struct Inner {
    broker: Broker,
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

struct Token {
    access: AccessToken,
    renew: SystemTime,
}

type Renewal = Shared<BoxFuture<'static, Result<AccessToken, Error>>>;

impl SignIn {
    /// A sign-in to the broker at `broker`, kept in `folder`, which is for sign-ins
    /// alone.
    pub fn new(broker: &str, folder: impl Into<PathBuf>) -> Result<SignIn, Error> {
        let broker = Broker::parse(broker)?;
        Ok(SignIn(Arc::new(Inner {
            http: Http::new()?,
            store: Store::new(folder.into(), &broker),
            held: Mutex::new(Held::None),
            renewing: tokio::sync::Mutex::new(None),
            broker,
        })))
    }

    /// Reads the selected broker's public metadata, then signs in using its advertised
    /// method. Browser sign-in uses the advertised provider. IAM verifies a signed whoami call.
    pub async fn login(&self, open: impl FnOnce(&str)) -> Result<LoginMethod, Error> {
        let inner = &self.0;
        let url = inner.broker.join(zae_tunnel_native::DOCUMENT);
        let document = inner.http.get(&url).await?;
        let metadata: serde_json::Value = serde_json::from_slice(&document)
            .map_err(|_| Error::BrokerUnreachable(format!("{url}: invalid broker metadata")))?;
        match metadata.get("authentication") {
            None => {
                let server = Server::from_document(&inner.http, &inner.broker, &document).await?;
                self.browser_login(server, open).await?;
                Ok(LoginMethod::Browser)
            }
            Some(value) if value.as_str() == Some("aws_iam") => {
                #[cfg(feature = "iam")]
                {
                    let caller =
                        crate::caller::Caller::iam(inner.broker.as_str(), Some(&metadata))?;
                    crate::Client::from_caller(caller).iam_principal().await?;
                    Ok(LoginMethod::Iam)
                }
                #[cfg(not(feature = "iam"))]
                Err(Error::SignInNeeded("this build has no IAM support".into()))
            }
            Some(_) => Err(Error::SignInNeeded(
                "unknown broker authentication method".into(),
            )),
        }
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
        let server = inner.read_server().await?;
        self.browser_login(server, open).await
    }

    async fn browser_login(
        &self,
        mut server: Server,
        open: impl FnOnce(&str),
    ) -> Result<(), Error> {
        let inner = &*self.0;
        let external = server.oidc.is_some();
        let callback = Callback::listen(server.redirect())
            .await
            .map_err(|error| Error::SignInNeeded(format!("no port to come back to: {error}")))?;
        let redirect = callback.redirect().clone();
        let (address, state, verifier) = server.authorize(&redirect);
        open(address.as_str());
        // While the person signs in.
        let issuer = server.issuer.clone();
        let confirmed = server.confirm(&inner.http);
        let (code, ()) = tokio::join!(
            callback.answer(state.secret(), &issuer, external),
            confirmed
        );
        let code = code?;
        let tokens = server
            .exchange(&inner.http, code, &redirect, verifier)
            .await?;
        let Some(refresh_token) = tokens.refresh.clone() else {
            return Err(Error::SignInNeeded("there is no refresh token".into()));
        };
        let mut kept = server.kept(refresh_token, None);
        let checked = server.check(&inner.http, &tokens).await;
        let put = match checked {
            Ok(subject) => {
                kept.subject = subject;
                inner.put(&kept, tokens).await
            }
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

    /// The mapped external subject verified at sign-in and on renewal.
    pub fn external_subject(&self) -> Result<Option<String>, Error> {
        Ok(self.0.store.read()?.and_then(|kept| kept.subject))
    }

    /// A current access token: the one held, or a renewed one when that is about to
    /// expire. Callers at the same time share one renewal. Nobody is asked anything.
    pub async fn access_token(&self) -> Result<AccessToken, Error> {
        let renewal = {
            let mut held = self.0.held();
            match &*held {
                Held::Token(token) if SystemTime::now() < token.renew => {
                    return Ok(token.access.clone());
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

    /// Removes local browser credentials after the broker switches to IAM. No
    /// previously issued token is disclosed to the new authentication service.
    pub fn forget_browser_credentials(&self) -> Result<(), Error> {
        let (removed, unlisted) = self.0.take_local();
        let mut errors = unlisted.into_iter().collect::<Vec<_>>();
        errors.extend(
            removed
                .into_iter()
                .filter_map(|taken| taken.removed.err())
                .map(|e| e.to_string()),
        );
        if errors.is_empty() {
            Ok(())
        } else {
            Err(Error::SignOutIncomplete(errors.join("; ")))
        }
    }

    /// Signs out on this machine: removes the file, forgets the access token and
    /// revokes the refresh token (RFC 7009), where the broker's metadata document says.
    /// Then it ends the user pool's own session in the browser, so that the next
    /// sign-in there asks the person again: `open` is called once, with the address of
    /// the user pool's sign-out page to open in their browser, and must not wait for
    /// them. The sign-out page sends the browser back to this process. The person's
    /// sign-ins on other machines and in other browsers hold. With an external OpenID
    /// provider only the CLI refresh token is revoked. The browser stays signed in.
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
    pub async fn sign_out(&self, open: impl FnOnce(&str)) -> Result<(), Error> {
        let inner = &*self.0;
        let (taken, unlisted) = inner.take_local();
        let signed_in = taken
            .last()
            .and_then(|it| it.kept.as_ref().ok().cloned().flatten());
        // Cognito revocation and browser logout share one metadata read. An Entra
        // sign-in can be removed without contacting either server.
        let server = tokio::sync::OnceCell::new();
        let late = async { inner.renewing.lock().await.take() };
        let (reasons, late) = tokio::join!(inner.revoke_all(taken, &server), late);
        let mut reasons = reasons;
        reasons.extend(unlisted.map(|why| format!("the sign-ins cannot be listed: {why}")));
        reasons.extend(late.map(|error| may_still_hold(&error)));
        if signed_in.as_ref().is_none_or(|kept| kept.entra.is_none()) {
            let server = server.get_or_init(|| inner.read_server()).await;
            let browser = inner
                .sign_out_of_browser(server, signed_in.as_ref(), open)
                .await;
            reasons.extend(
                browser
                    .err()
                    .map(|why| format!("the browser's sign-in may still hold: {why}")),
            );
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
    fn take_local(&self) -> (Vec<Taken>, Option<String>) {
        let mut held = self.held();
        *held = Held::None;
        let abandoned = self.store.abandoned();
        let unlisted = abandoned.as_ref().err().map(ToString::to_string);
        let abandoned = abandoned.unwrap_or_default();
        let mut taken: Vec<_> = abandoned.iter().map(|it| self.store.take_at(it)).collect();
        taken.push(self.store.take());
        (taken, unlisted)
    }

    async fn read_server(&self) -> Result<Server, Error> {
        Server::read(&self.http, &self.broker).await
    }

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

    /// Finishes each sign-out that was cut off. One that cannot be finished stays, for a
    /// later run or for a sign-out, which says it.
    async fn clear(&self) {
        for file in self.store.abandoned().unwrap_or_default() {
            if let Ok(Some(kept)) = self.store.read_at(&file)
                && self.revoke(&kept).await.is_ok()
            {
                let _ = remove(&file);
            }
        }
    }

    /// Ends the user pool's session in the browser, and says why it could not. The
    /// session is the user pool's that the sign-in came from, when there was one.
    async fn sign_out_of_browser(
        &self,
        server: &Result<Server, Error>,
        signed_in: Option<&Kept>,
        open: impl FnOnce(&str),
    ) -> Result<(), String> {
        let server = match signed_in {
            Some(kept) => came_from(server, kept),
            None => server.as_ref().map_err(Clone::clone),
        };
        let server = server.map_err(|error| error.to_string())?;
        if server.uses_entra() || server.oidc.is_some() {
            return Ok(());
        }
        if server.signed_out().is_empty() {
            let broker = self.broker.as_str();
            return Err(format!("{broker} names no post_logout_redirect_uris"));
        }
        let Some(back) = SignedOut::listen(server.signed_out()).await else {
            return Err("no port to come back to is free".into());
        };
        let address = server
            .logout(back.address())
            .map_err(|error| error.to_string())?;
        open(address.as_str());
        let came_back = tokio::time::timeout(BROWSER_PATIENCE, back.back()).await;
        came_back.map_err(|_| {
            let minutes = BROWSER_PATIENCE.as_secs() / 60;
            format!("the browser did not come back within {minutes} minutes")
        })
    }

    /// Revokes the refresh token of each sign-in that was taken away, and says what
    /// could not be done.
    async fn revoke_all(
        &self,
        taken: Vec<Taken>,
        server: &tokio::sync::OnceCell<Result<Server, Error>>,
    ) -> Vec<String> {
        let mut reasons = Vec::new();
        for Taken { kept, removed } in taken {
            let removed = removed.err();
            reasons.extend(removed.map(|error| format!("the sign-in cannot be removed: {error}")));
            let revoked = match kept {
                Ok(Some(kept)) if kept.entra.is_some() => Ok(()),
                Ok(Some(kept)) => {
                    let metadata = server.get_or_init(|| self.read_server()).await;
                    match came_from(metadata, &kept) {
                        Ok(server) => server.revoke(&self.http, &kept.refresh_token).await,
                        Err(error) => Err(error),
                    }
                }
                Ok(None) => Ok(()),
                Err(error) => Err(error),
            };
            reasons.extend(revoked.err().map(|error| may_still_hold(&error)));
        }
        reasons
    }

    /// The authorization server, when it is the one the sign-in came from.
    async fn server(&self, kept: &Kept) -> Result<Server, Error> {
        let server = self.read_server().await;
        came_from(&server, kept)?;
        server
    }

    /// Revokes the refresh token that was kept.
    async fn revoke(&self, kept: &Kept) -> Result<(), Error> {
        if kept.entra.is_some() {
            return Ok(());
        }
        let server = self.server(kept).await?;
        server.revoke(&self.http, &kept.refresh_token).await
    }

    /// Gets a new access token for the refresh token that is kept, and holds it.
    async fn renew(&self) -> Result<AccessToken, Error> {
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
                    let new = server.kept(
                        token.unwrap_or_else(|| kept.refresh_token.clone()),
                        kept.subject.clone(),
                    );
                    // Kept before the check, which can fail when the old one no longer
                    // holds.
                    let replaced = self.replace(&kept, &new);
                    if let Ok(true) = replaced {
                        // It is in the file, where a sign-out finds it.
                        drop(renewing);
                        let checked = server.check(&self.http, &tokens).await;
                        let mut held = self.held();
                        if self.store.read()?.as_ref() == Some(&new) {
                            if checked? != kept.subject {
                                return Err(Error::SignInNeeded(
                                    "the renewed token names a different owner".into(),
                                ));
                            }
                            let access = tokens.access.clone();
                            *held = Held::Token(tokens.into());
                            return Ok(access);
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
                    if !server.uses_entra() && matches!(self.store.read(), Ok(None)) {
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
            renew: tokens.expires - EARLY,
        }
    }
}

impl<'c> AsyncHttpClient<'c> for Http {
    type Error = Unreachable;
    type Future = BoxFuture<'c, Result<HttpResponse, Unreachable>>;

    fn call(&'c self, request: HttpRequest) -> Self::Future {
        self.send(request).boxed()
    }
}

impl fmt::Debug for SignIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignIn")
            .field("broker", &self.0.broker.as_str())
            .finish_non_exhaustive()
    }
}
