//! The sign-in at GitHub, between a client's authorization request and its code: the
//! redirect to GitHub, the callback, the cookie that ties the callback to the browser
//! that began it, and the one-time state (spec #360, decision 29). The library has no
//! part of it but checking the request and issuing the code.

use std::time::Duration;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use http::{HeaderValue, StatusCode, header};
use lambda_http::{Body, Response};
use oauth_as::{
    AuthorizationRequest, ErrorCode, ErrorResponse,
    authorization::{
        AuthorizationError, AuthorizationErrorRedirect, ValidatedAuthorizationRequest,
    },
    server::UserApproval,
    store::Storage,
};
use serde::{Deserialize, Serialize};
use url::form_urlencoded;

use crate::{Issuer, github::Failed, page};

/// Where GitHub sends a person back.
pub const CALLBACK: &str = "/github/callback";

/// The cookie that ties a sign-in at GitHub to the browser that began it.
const COOKIE: &str = "zae_tunnel_sign_in";

/// How long a person has to sign in at GitHub.
const PATIENCE: Duration = Duration::from_mins(10);

/// What the table keeps of a sign-in while the person is at GitHub, under its state.
#[derive(Serialize, Deserialize)]
struct Waiting {
    /// The client's authorization request, as it came.
    query: String,
    /// The digest of the cookie the browser was given.
    cookie: String,
}

/// 32 bytes no one can guess.
fn random() -> String {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).expect("the system has randomness");
    URL_SAFE_NO_PAD.encode(bytes)
}

fn digest(secret: &str) -> String {
    use sha2::{Digest, Sha256};
    URL_SAFE_NO_PAD.encode(Sha256::digest(secret.as_bytes()))
}

fn redirect(location: &str) -> Response<Body> {
    let mut answer = Response::new(Body::Empty);
    *answer.status_mut() = StatusCode::FOUND;
    if let Ok(location) = HeaderValue::from_str(location) {
        answer.headers_mut().insert(header::LOCATION, location);
    }
    let no_store = HeaderValue::from_static("no-store");
    answer.headers_mut().insert(header::CACHE_CONTROL, no_store);
    answer
}

/// The library's refusal of a request: back to the client where it may redirect, and a
/// page where it may not.
fn refused(error: AuthorizationError) -> Response<Body> {
    match error {
        AuthorizationError::Redirect(back) => redirect(&back.location()),
        AuthorizationError::Direct(error) => {
            let why = error.error_description.as_deref().unwrap_or_default();
            let status = match error.error {
                ErrorCode::ServerError => StatusCode::INTERNAL_SERVER_ERROR,
                _ => StatusCode::BAD_REQUEST,
            };
            page(status, &format!("{}: {why}", error.error.as_str()))
        }
    }
}

/// Sends a person back to the client they came from, with why they have no code.
fn back(request: &ValidatedAuthorizationRequest, error: ErrorCode, why: String) -> Response<Body> {
    let error = AuthorizationErrorRedirect {
        redirect_uri: request.redirect_uri.clone(),
        error: ErrorResponse::new(error).with_description(why),
        state: request.state.clone(),
        iss: request.issuer.clone(),
    };
    redirect(&error.location())
}

fn pairs(query: &str) -> Vec<(String, String)> {
    let pairs = form_urlencoded::parse(query.as_bytes());
    pairs.into_owned().collect()
}

/// The one value of `name`, or `None` where there is none or more than one.
fn one<'a>(pairs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    let mut found = pairs.iter().filter(|(key, _)| key == name);
    let first = found.next()?;
    found.next().is_none().then_some(first.1.as_str())
}

impl Issuer {
    fn callback_address(&self) -> String {
        format!("{}{CALLBACK}", self.address)
    }

    /// The authorization endpoint: checks the request, keeps it, and sends the person to
    /// GitHub with a cookie for the callback.
    pub(crate) async fn authorize(&self, query: &str) -> Response<Body> {
        let asked = pairs(query);
        if let Some(address) = one(&asked, "client_id").filter(|c| self.clients.document(c)) {
            // At each authorization request, and kept for the library to read: the code and
            // its renewals are the client's as it was then (spec #360, decision 27).
            let client = match self.documents.client(address).await {
                Ok(client) => client,
                Err(why) => {
                    tracing::warn!(address, why, "a client's document was refused");
                    let why = format!("invalid_client: {why}");
                    return page(StatusCode::BAD_REQUEST, &why);
                }
            };
            if let Err(error) = self.store.put_client(client).await {
                tracing::error!(%error, "a client's document could not be kept");
                return page(StatusCode::SERVICE_UNAVAILABLE, "Try again in a moment.");
            }
        }
        let request = match self.validated(&asked).await {
            Ok(request) => request,
            Err(refusal) => return refusal,
        };
        let cookie = random();
        let waiting = Waiting {
            query: query.to_owned(),
            cookie: digest(&cookie),
        };
        let state = random();
        let kept = self.store.keep("waiting", &state, &waiting, PATIENCE).await;
        if let Err(error) = kept {
            tracing::error!(%error, "a sign-in could not be kept");
            let why = "the sign-in could not be started; try again".to_owned();
            return back(&request, ErrorCode::TemporarilyUnavailable, why);
        }
        let github = self.github.as_ref().expect("a GitHub App");
        let mut answer = redirect(&github.sign_in(&self.callback_address(), &state));
        let cookie = format!(
            "{COOKIE}={cookie}; Max-Age={}; Path={CALLBACK}; Secure; HttpOnly; SameSite=Lax",
            PATIENCE.as_secs()
        );
        let cookie = HeaderValue::from_str(&cookie).expect("a cookie of base64");
        answer.headers_mut().insert(header::SET_COOKIE, cookie);
        answer
    }

    /// An authorization request the library takes, for exactly the one broker admitted to.
    async fn validated(
        &self,
        asked: &[(String, String)],
    ) -> Result<ValidatedAuthorizationRequest, Response<Body>> {
        // The table may hold a client that an earlier configuration registered, and the
        // library takes any client the table holds.
        let client = one(asked, "client_id");
        if !client.is_some_and(|client| self.clients.lists(client)) {
            tracing::warn!(client, "an authorization request named a client not taken");
            let why = "invalid_client: this issuer does not take this client";
            return Err(page(StatusCode::BAD_REQUEST, why));
        }
        let asked = asked
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()));
        let request = AuthorizationRequest::from_pairs(asked);
        let request = self.server.validate_authorization_request(&request).await;
        let request = request.map_err(refused)?;
        let admitted = self.admission.as_ref().map(|admission| &admission.address);
        match request.resource.as_slice() {
            [resource] if Some(resource) == admitted => Ok(request),
            // With no resource the library signs for its default audience
            // (tests/sign_in.rs).
            _ => {
                let why = "ask for one resource, the address of a broker this issuer admits to";
                Err(back(&request, ErrorCode::InvalidTarget, why.to_owned()))
            }
        }
    }

    /// Where GitHub sends the person back: who they are, and then the code, or why there
    /// is none.
    pub(crate) async fn callback(&self, query: &str, cookies: &str) -> Response<Body> {
        let came = pairs(query);
        let gone = || {
            let why = "This sign-in has ended or was already used. Start it again.";
            page(StatusCode::BAD_REQUEST, why)
        };
        let Some(state) = one(&came, "state") else {
            return gone();
        };
        let waiting = match self.store.take_kept::<Waiting>("waiting", state).await {
            Ok(Some(waiting)) => waiting,
            Ok(None) => return gone(),
            Err(error) => {
                tracing::error!(%error, "a sign-in could not be read");
                return page(StatusCode::SERVICE_UNAVAILABLE, "Try again in a moment.");
            }
        };
        // The state is spent whatever comes of it, so that a callback with no cookie or
        // another browser's cannot be tried again with the right one.
        let cookie = cookies.split(';').find_map(|cookie| {
            let (name, value) = cookie.trim().split_once('=')?;
            (name == COOKIE).then_some(value)
        });
        if cookie.map(digest) != Some(waiting.cookie) {
            tracing::warn!("a sign-in came back to a browser that did not begin it");
            return gone();
        }
        let request = match self.validated(&pairs(&waiting.query)).await {
            Ok(request) => request,
            Err(refusal) => return refusal,
        };
        let Some(code) = one(&came, "code") else {
            let why = "the sign-in at GitHub was not finished".to_owned();
            return back(&request, ErrorCode::AccessDenied, why);
        };
        let github = self.github.as_ref().expect("a GitHub App");
        let person = match github.person(code, &self.callback_address()).await {
            Ok(person) => person,
            Err(Failed::Unreachable(why)) => {
                tracing::error!(why, "GitHub could not be asked who signed in");
                let why = "GitHub could not be asked; try again".to_owned();
                return back(&request, ErrorCode::TemporarilyUnavailable, why);
            }
            Err(Failed::Refused(why)) => {
                tracing::warn!(why, "GitHub did not say who signed in");
                let why = "GitHub did not confirm who signed in; sign in again".to_owned();
                return back(&request, ErrorCode::AccessDenied, why);
            }
        };
        let (id, login) = (person.id, person.login.as_str());
        // A request is only ever taken for the broker admitted to (`validated`).
        let admission = self.admission.as_ref().expect("a broker admitted to");
        let resource = admission.address.as_str();
        let (organization, team) = (&admission.organization, &admission.team);
        match github.member(organization, team, login).await {
            Ok(true) => {}
            Ok(false) => {
                let why = format!("no member of {organization}/{team}");
                tracing::info!(resource, id, login, why, "refused at sign-in");
                let why = format!("{login} is not admitted to {resource}; ask its operator");
                return back(&request, ErrorCode::AccessDenied, why);
            }
            Err(Failed::Unreachable(why)) => {
                tracing::error!(resource, id, why, "GitHub could not be asked at sign-in");
                let why = "GitHub could not be asked; try again".to_owned();
                return back(&request, ErrorCode::TemporarilyUnavailable, why);
            }
            // GitHub refuses the App itself: only its operator can put that right.
            Err(Failed::Refused(why)) => {
                tracing::error!(resource, id, why, "GitHub refused the App at sign-in");
                let why = "GitHub refused this issuer; tell its operator".to_owned();
                return back(&request, ErrorCode::ServerError, why);
            }
        }
        let approval = UserApproval::granted(&request, format!("github:{id}"));
        match self.server.issue_authorization_code(approval).await {
            Ok(code) => {
                tracing::info!(resource, id, login, "admitted at sign-in");
                redirect(&code.location(&request.redirect_uri))
            }
            Err(error) => refused(error),
        }
    }
}
