//! PROTOTYPE (issue #352), throwaway: an issuer of ours that admits people by GitHub
//! organisation and team. `PROTOTYPE.md` beside this crate says what it is for and
//! which shortcuts it takes.
//!
//! OAuth's server side is `oauth-as`. Four things here are ours, in front of it:
//!
//! - the sign-in at GitHub, between the authorization request and its code;
//! - admission, asked of GitHub at that sign-in and before each renewal;
//! - the fetch of a client ID metadata document, for the clients the operator lists;
//! - the route for OpenID Connect discovery, which API Gateway's JWT authorizer reads.

use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

use http::{HeaderValue, Method, Request, StatusCode, header};
use lambda_http::{Body, Response};
use oauth_as::{
    AuthorizationRequest, Client, ClientAuth, ClientId, ErrorCode, ErrorResponse, GrantType,
    ScopeSet,
    authorization::{
        AuthorizationError, AuthorizationErrorRedirect, ValidatedAuthorizationRequest,
    },
    cimd::{CimdPolicy, ClientIdUrl, ValidatedClientIdDocument},
    http::{AuthorizationService, ServiceBuilder},
    jwt::{AccessTokenFormat, JwtConfig},
    server::{AuthorizationServer, ServerConfig, SystemClock, UserApproval},
    store::{RevocationWindow, Storage},
    token::RefreshTokenState,
};
use serde::{Deserialize, Serialize};
use url::form_urlencoded;
use zae_tunnel_native::Http;

pub mod github;
pub mod keys;
pub mod store;

use github::{CouldNotAsk, GitHub, Team};
use keys::TokenKey;
use store::Store;

/// The one scope: calling a broker.
pub const SCOPE: &str = "tunnels";

/// Where GitHub sends a person back.
const CALLBACK: &str = "/github/callback";

/// The cookie that ties a sign-in at GitHub to the browser that began it.
const COOKIE: &str = "zae_tunnel_sign_in";

/// How long a person has to sign in at GitHub.
const PATIENCE: Duration = Duration::from_mins(10);

/// How long a renewal that failed after its refresh token was spent may be tried again.
const RETRY: Duration = Duration::from_secs(30);

/// What the operator sets.
#[derive(Clone, Debug, Deserialize)]
pub struct Policy {
    /// Who is admitted to each resource. An address that is not here gets no token.
    pub resources: Vec<Admission>,
    pub clients: Clients,
    /// How long after the sign-in at GitHub a sign-in ends, whatever was renewed.
    #[serde(default = "eight_hours")]
    pub sign_in_seconds: u64,
    #[serde(default = "five_minutes")]
    pub access_token_seconds: u64,
}

fn eight_hours() -> u64 {
    8 * 60 * 60
}

fn five_minutes() -> u64 {
    5 * 60
}

/// One organisation and its teams, by the names an operator writes. A person in any
/// of the teams is admitted, and an empty list admits nobody.
#[derive(Clone, Debug, Deserialize)]
pub struct Admission {
    /// The resource's address: a broker's, as its clients write it.
    pub address: String,
    pub organization: String,
    pub teams: Vec<String>,
}

/// The clients the issuer takes, each named exactly.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Clients {
    /// URLs of client ID metadata documents.
    #[serde(default)]
    pub documents: Vec<String>,
    /// Registrations made beforehand.
    #[serde(default)]
    pub registered: Vec<Registered>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Registered {
    pub client_id: String,
    pub redirect_uris: Vec<String>,
}

/// An authorization request that waits for its person to come back from GitHub.
#[derive(Serialize, Deserialize)]
struct Waiting {
    query: String,
    cookie: String,
}

/// Whether a person may have a token for a resource, with why not for the log.
enum Admitted {
    Yes,
    No(String),
}

type Server = AuthorizationServer<Store, SystemClock>;

pub struct Issuer {
    address: String,
    policy: Policy,
    documents: CimdPolicy,
    server: Arc<Server>,
    service: AuthorizationService<Store, SystemClock>,
    store: Store,
    github: GitHub,
    http: Http,
    /// For tests on loopback, where no document has an `https` address: the start
    /// of a document's URL, and what it is fetched from instead.
    fetch_from: Option<(String, String)>,
}

fn scopes() -> ScopeSet {
    ScopeSet::parse(SCOPE).expect("a scope")
}

fn random() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

fn page(status: StatusCode, text: &str) -> Response<Body> {
    let mut answer = Response::new(Body::Text(format!("{text}\n")));
    *answer.status_mut() = status;
    let plain = HeaderValue::from_static("text/plain; charset=utf-8");
    answer.headers_mut().insert(header::CONTENT_TYPE, plain);
    answer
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

/// OAuth's error at the token endpoint (RFC 6749, section 5.2).
fn token_error(status: StatusCode, error: &str, description: &str) -> Response<Body> {
    let body = serde_json::json!({"error": error, "error_description": description});
    let mut answer = Response::new(Body::Text(body.to_string()));
    *answer.status_mut() = status;
    let headers = answer.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    answer
}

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
    redirect(
        &AuthorizationErrorRedirect {
            redirect_uri: request.redirect_uri.clone(),
            error: ErrorResponse::new(error).with_description(why),
            state: request.state.clone(),
            iss: request.issuer.clone(),
        }
        .location(),
    )
}

fn pairs(query: &str) -> Vec<(String, String)> {
    form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect()
}

fn one<'a>(pairs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    let mut found = pairs.iter().filter(|(key, _)| key == name);
    let first = found.next()?;
    found.next().is_none().then_some(first.1.as_str())
}

impl Issuer {
    /// An issuer at `address`, which is its `iss`. `keys` are the token keys: the
    /// first signs, and the public halves of the others stay published.
    pub async fn new(
        address: &str,
        policy: Policy,
        store: Store,
        mut keys: Vec<TokenKey>,
        github: GitHub,
    ) -> Result<Issuer, String> {
        let address = address.trim_end_matches('/').to_owned();
        let mut documents = CimdPolicy::new();
        // A command line comes back to this machine, which is no origin of its
        // document's. `document` holds the rule that takes its place.
        documents.redirect_uris_same_origin = false;
        documents.registration_bounds.allowed_scopes = scopes();

        // Built so that the first key signs and the rest are retired.
        keys.reverse();
        let mut keys = keys.into_iter();
        let oldest = keys.next().ok_or("no token key")?;
        // A token for no resource is for nobody: no broker has this address.
        let mut tokens = JwtConfig::new(oldest, format!("{address}/no-resource"));
        for key in keys {
            tokens = tokens.rotate_to(key);
        }

        let mut config = ServerConfig::new(address.clone(), format!("{address}/device"));
        config.cimd = Some(Box::new(documents.clone()));
        config.jwks_uri = Some(format!("{address}/jwks"));
        config.scopes_supported = Some(vec![SCOPE.to_owned()]);
        let resources = || {
            policy
                .resources
                .iter()
                .map(|resource| resource.address.as_str())
        };
        // Without this list the library signs a token for any address a client names.
        config.allowed_resources = Some(resources().map(Into::into).collect());
        config.protected_resources = Some(resources().map(str::to_owned).collect());
        config.access_token_format = AccessTokenFormat::Jwt(Box::new(tokens));
        config.access_token_ttl = Duration::from_secs(policy.access_token_seconds);
        config.refresh_token_ttl = Some(Duration::from_secs(policy.sign_in_seconds));
        config.refresh_retry_window = RETRY;

        // `new` and not `try_new`: the second wants a verifier for RS256 in the process,
        // and this issuer verifies no token of its own.
        let server = Arc::new(AuthorizationServer::new(config, store.clone()));
        for registered in &policy.clients.registered {
            let client = Client {
                client_id: ClientId::new(registered.client_id.clone()),
                auth: ClientAuth::Public,
                grant_types: vec![GrantType::AuthorizationCode, GrantType::RefreshToken],
                redirect_uris: registered.redirect_uris.clone(),
                allowed_scopes: scopes(),
                default_scopes: ScopeSet::empty(),
                name: None,
                registration: None,
            };
            let put = server.register_client(client).await;
            put.map_err(|error| format!("a registered client: {error}"))?;
        }
        let service = ServiceBuilder::new(Arc::clone(&server)).build();
        let service = service.map_err(|error| format!("the service: {error}"))?;
        let http = Http::new(concat!("zae-tunnel-issuer/", env!("CARGO_PKG_VERSION")));
        Ok(Issuer {
            address,
            policy,
            documents,
            server,
            service,
            store,
            github,
            http: http.map_err(|error| error.to_string())?,
            fetch_from: None,
        })
    }

    /// For tests on loopback: fetches a document whose URL starts with `listed` from
    /// `served` instead. The client id stays the URL as listed.
    #[doc(hidden)]
    pub fn fetch_documents_from(&mut self, listed: &str, served: &str) {
        self.fetch_from = Some((listed.to_owned(), served.to_owned()));
    }

    /// The policy of a resource, by its address.
    fn admission(&self, resource: &str) -> Option<&Admission> {
        let mut resources = self.policy.resources.iter();
        resources.find(|admission| admission.address == resource)
    }

    /// Answers one request.
    pub async fn handle(&self, request: lambda_http::Request) -> Response<Body> {
        let path = request.uri().path().to_owned();
        let query = request.uri().query().unwrap_or_default().to_owned();
        match (request.method(), path.as_str()) {
            (&Method::GET, "/authorize") => self.authorize(&query).await,
            (&Method::GET, CALLBACK) => {
                let cookies = request.headers().get_all(header::COOKIE);
                let cookies: Vec<&str> = cookies.iter().filter_map(|c| c.to_str().ok()).collect();
                self.callback(&query, &cookies.join("; ")).await
            }
            (
                &Method::GET,
                "/.well-known/openid-configuration" | "/.well-known/oauth-authorization-server",
            ) => {
                // oauth-as advertises its device grant even when the host supplies no
                // device flow. Both discovery paths describe what this issuer serves.
                let mut metadata =
                    serde_json::to_value(self.server.metadata()).expect("serializable metadata");
                metadata
                    .as_object_mut()
                    .expect("metadata object")
                    .remove("device_authorization_endpoint");
                metadata["grant_types_supported"] =
                    serde_json::json!(["authorization_code", "refresh_token"]);
                Response::builder()
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::Text(metadata.to_string()))
                    .expect("valid discovery response")
            }
            (&Method::POST, "/device_authorization") => {
                page(StatusCode::NOT_FOUND, "Unknown endpoint")
            }
            (&Method::POST, "/token") => {
                let form = pairs(&String::from_utf8_lossy(request.body()));
                if let Some(grant) = one(&form, "grant_type")
                    && !matches!(grant, "authorization_code" | "refresh_token")
                {
                    return token_error(
                        StatusCode::BAD_REQUEST,
                        "unsupported_grant_type",
                        "The issuer supports authorization code and refresh token grants.",
                    );
                }
                if one(&form, "grant_type") == Some("refresh_token")
                    && let Some(token) = one(&form, "refresh_token")
                    && let Some(refusal) = self.renewal(token).await
                {
                    return refusal;
                }
                self.library(request).await
            }
            _ => self.library(request).await,
        }
    }

    /// OAuth's own answer, from the library.
    async fn library(&self, request: lambda_http::Request) -> Response<Body> {
        let request = request.map(|body| oauth_as::http::Body::from(body.to_vec()));
        let answer = self.service.handle(request).await;
        answer.map(|body| {
            let bytes = body.into_bytes();
            match bytes.is_empty() {
                true => Body::Empty,
                false => Body::Text(String::from_utf8_lossy(&bytes).into_owned()),
            }
        })
    }

    /// The authorization endpoint: checks the request as the library does, keeps it,
    /// and sends the person to GitHub.
    async fn authorize(&self, query: &str) -> Response<Body> {
        let asked = pairs(query);
        if let Some(client) = one(&asked, "client_id")
            && client.starts_with("https://")
            && let Err(why) = self.document(client).await
        {
            tracing::warn!(client, why, "a client's document was not taken");
            return page(StatusCode::BAD_REQUEST, &format!("invalid_client: {why}"));
        }
        let request = match self.validated(&asked).await {
            Ok(request) => request,
            Err(refusal) => return refusal,
        };
        let waiting = Waiting {
            query: query.to_owned(),
            cookie: random(),
        };
        let state = random();
        if let Err(error) = self.store.keep("waiting", &state, &waiting, PATIENCE).await {
            tracing::error!(%error, "a sign-in could not be kept");
            let why = "the sign-in could not be started".to_owned();
            return back(&request, ErrorCode::ServerError, why);
        }
        let callback = format!("{}{CALLBACK}", self.address);
        let mut answer = redirect(&self.github.sign_in(&callback, &state));
        let cookie = format!(
            "{COOKIE}={}; Max-Age={}; Path={CALLBACK}; Secure; HttpOnly; SameSite=Lax",
            waiting.cookie,
            PATIENCE.as_secs()
        );
        if let Ok(cookie) = HeaderValue::from_str(&cookie) {
            answer.headers_mut().insert(header::SET_COOKIE, cookie);
        }
        answer
    }

    /// An authorization request the library takes, for exactly one resource that has
    /// a policy.
    async fn validated(
        &self,
        asked: &[(String, String)],
    ) -> Result<ValidatedAuthorizationRequest, Response<Body>> {
        let asked = asked
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()));
        let request = AuthorizationRequest::from_pairs(asked);
        let request = self.server.validate_authorization_request(&request).await;
        let request = request.map_err(refused)?;
        match request.resource.as_slice() {
            [resource] if self.admission(resource).is_some() => Ok(request),
            // With no resource the library would sign for its default audience.
            _ => {
                let why = "ask for one resource, the address of a broker of this issuer";
                Err(back(&request, ErrorCode::InvalidTarget, why.to_owned()))
            }
        }
    }

    /// Fetches the client ID metadata document of a client the operator lists, and
    /// makes the client it describes known to the library.
    async fn document(&self, url: &str) -> Result<(), String> {
        if !self
            .policy
            .clients
            .documents
            .iter()
            .any(|listed| listed == url)
        {
            return Err("the operator of this issuer does not list this client".into());
        }
        let parsed = ClientIdUrl::parse(url, &self.documents);
        let parsed = parsed.map_err(|error| format!("its client id: {error:?}"))?;
        let from = match &self.fetch_from {
            Some((listed, served)) => url.replacen(listed, served, 1),
            None => url.to_owned(),
        };
        let request = Request::get(from)
            .header(header::ACCEPT, "application/json")
            .body(Vec::new())
            .map_err(|error| error.to_string())?;
        // No redirect is followed.
        let answer = self.http.exchange(request).await;
        let answer = answer.map_err(|error| format!("its document: {error}"))?;
        let kind = answer.headers().get(header::CONTENT_TYPE);
        let kind = kind.and_then(|kind| kind.to_str().ok()).unwrap_or_default();
        tracing::info!(
            url,
            status = answer.status().as_u16(),
            bytes = answer.body().len(),
            kind,
            "fetched a client's document"
        );
        if answer.status() != StatusCode::OK {
            return Err(format!(
                "its document answered {}",
                answer.status().as_u16()
            ));
        }
        if !kind.contains("json") {
            return Err("its document is not JSON".into());
        }
        let document = ValidatedClientIdDocument::validate(&parsed, answer.body(), &self.documents);
        let document = document.map_err(|error| format!("its document: {error:?}"))?;
        let client = document.to_client();
        let origin = url::Url::parse(url).map_err(|error| error.to_string())?;
        let origin = origin.origin().ascii_serialization();
        // In place of the library's same-origin rule: the document's own origin, or
        // this machine by its address, at a port.
        let allowed = |redirect: &String| {
            redirect
                .strip_prefix(&origin)
                .is_some_and(|rest| rest.starts_with('/'))
                || redirect.starts_with("http://127.0.0.1:")
                || redirect.starts_with("http://[::1]:")
        };
        if client.redirect_uris.is_empty() || !client.redirect_uris.iter().all(allowed) {
            return Err("its document names a redirect that is not its own".into());
        }
        let put = self.store.put_client(client).await;
        put.map_err(|error| {
            tracing::error!(%error, "a client could not be kept");
            "it could not be kept".to_owned()
        })
    }

    /// Where GitHub sends the person back: who they are, whether they are admitted,
    /// and then the code, or the reason there is none.
    async fn callback(&self, query: &str, cookies: &str) -> Response<Body> {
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
        let ours = format!("{COOKIE}={}", waiting.cookie);
        if !cookies.split(';').any(|cookie| cookie.trim() == ours) {
            tracing::warn!("a sign-in came back in another browser than began it");
            return gone();
        }
        let request = match self.validated(&pairs(&waiting.query)).await {
            Ok(request) => request,
            Err(refusal) => return refusal,
        };
        let resource = request.resource[0].clone();
        let Some(code) = one(&came, "code") else {
            let why = one(&came, "error").unwrap_or("no code");
            tracing::info!(resource, why, "GitHub sent a person back with no code");
            let why = "the sign-in at GitHub was not finished".to_owned();
            return back(&request, ErrorCode::AccessDenied, why);
        };
        let callback = format!("{}{CALLBACK}", self.address);
        let person = match self.github.person(code, &callback).await {
            Ok(person) => person,
            Err(CouldNotAsk(why)) => {
                tracing::error!(resource, why, "GitHub could not be asked who signed in");
                let why = "GitHub could not be asked; try again".to_owned();
                return back(&request, ErrorCode::TemporarilyUnavailable, why);
            }
        };
        let (id, login) = (person.id, person.login.as_str());
        match self.admitted(&resource, id, Some(login)).await {
            Ok(Admitted::Yes) => {}
            Ok(Admitted::No(why)) => {
                tracing::info!(resource, id, login, why, "refused at sign-in");
                let why = format!("{login} is not admitted to {resource}; ask its operator");
                return back(&request, ErrorCode::AccessDenied, why);
            }
            Err(CouldNotAsk(why)) => {
                tracing::error!(resource, id, why, "GitHub could not be asked at sign-in");
                let why = "GitHub could not be asked; try again".to_owned();
                return back(&request, ErrorCode::TemporarilyUnavailable, why);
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

    /// Whether a person is in a team that the resource's policy admits. A team is
    /// held to the ids its names had when the issuer first resolved them.
    async fn admitted(
        &self,
        resource: &str,
        id: u64,
        login: Option<&str>,
    ) -> Result<Admitted, CouldNotAsk> {
        let Some(admission) = self.admission(resource) else {
            return Ok(Admitted::No("the resource has no policy".into()));
        };
        if admission.teams.is_empty() {
            return Ok(Admitted::No("the resource's policy names no team".into()));
        }
        let login = match login {
            Some(login) => login.to_owned(),
            // GitHub asks membership by login, and a login can change.
            None => match self.github.login(id).await? {
                Some(login) => login,
                None => return Ok(Admitted::No("GitHub has no such account".into())),
            },
        };
        let mut why = Vec::new();
        for slug in &admission.teams {
            let name = format!("{}/{slug}", admission.organization);
            let pin = format!("{resource} {name}");
            let kept = |error| CouldNotAsk(format!("the table: {error}"));
            let team = match self.store.kept::<Team>("team", &pin).await.map_err(kept)? {
                Some(team) => team,
                None => match self.github.team(&admission.organization, slug).await? {
                    Some(team) => {
                        let (organization, id) = (team.organization, team.team);
                        tracing::info!(resource, name, organization, team = id, "resolved a team");
                        self.store
                            .keep_first("team", &pin, team)
                            .await
                            .map_err(kept)?
                    }
                    None => {
                        tracing::error!(resource, name, "a team the policy names is missing");
                        why.push(format!("{name} is missing"));
                        continue;
                    }
                },
            };
            if self.github.member(&team, &login).await? {
                return Ok(Admitted::Yes);
            }
            if self.github.exists(&team).await? {
                why.push(format!("no member of {name} (team {})", team.team));
            } else {
                let id = team.team;
                tracing::error!(resource, name, team = id, "a team the policy names is gone");
                why.push(format!("{name} (team {id}) is gone"));
            }
        }
        Ok(Admitted::No(why.join("; ")))
    }

    /// The check before a renewal, which the library has no hook for. `None` lets
    /// the renewal go on to the library; an answer is the refusal.
    ///
    /// A renewal is refused for good when the sign-in's time is over or GitHub says
    /// the person is no longer admitted, and its family of tokens is revoked. When
    /// GitHub cannot be asked nothing is spent, and the same refresh token renews
    /// later.
    async fn renewal(&self, token: &str) -> Option<Response<Body>> {
        let unavailable = || {
            let why = "membership could not be checked; try again";
            let mut answer = token_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "temporarily_unavailable",
                why,
            );
            let soon = HeaderValue::from_static("5");
            answer.headers_mut().insert(header::RETRY_AFTER, soon);
            Some(answer)
        };
        let record = match self.store.get_refresh_token(token).await {
            Ok(Some(record)) => record,
            // The library's to refuse.
            Ok(None) => return None,
            Err(error) => {
                tracing::error!(%error, "a refresh token could not be read");
                return unavailable();
            }
        };
        // A spent token with no stored answer is a replay, which the library refuses and
        // answers by revoking the family. A spent token that carries one is a retry,
        // which the library answers with the tokens it stored: asked first, so that a
        // person removed since is refused and not handed them again.
        if record.state != RefreshTokenState::Active && record.retry.is_none() {
            return None;
        }
        let resource = record.resource.first().cloned().unwrap_or_default();
        let subject = record.subject.clone().unwrap_or_default();
        let now = SystemTime::now();
        let ended = record.grant_established_at + Duration::from_secs(self.policy.sign_in_seconds);
        let admitted = if now >= ended {
            Ok(Admitted::No("the sign-in's time is over".into()))
        } else {
            match subject
                .strip_prefix("github:")
                .and_then(|id| id.parse().ok())
            {
                Some(id) => self.admitted(&resource, id, None).await,
                None => Ok(Admitted::No("the subject is no GitHub account".into())),
            }
        };
        match admitted {
            Ok(Admitted::Yes) => {
                tracing::info!(resource, subject, "admitted at a renewal");
                None
            }
            Ok(Admitted::No(why)) => {
                tracing::info!(resource, subject, why, "refused at a renewal");
                let window = RevocationWindow {
                    recorded_at: now,
                    until: ended.max(now) + RETRY,
                };
                let revoked = self
                    .store
                    .revoke_token_family(&record.family_id, window)
                    .await;
                if let Err(error) = revoked {
                    tracing::error!(%error, "a sign-in could not be revoked");
                    return unavailable();
                }
                let why = "the sign-in has ended; sign in again";
                Some(token_error(StatusCode::BAD_REQUEST, "invalid_grant", why))
            }
            Err(CouldNotAsk(why)) => {
                tracing::error!(
                    resource,
                    subject,
                    why,
                    "GitHub could not be asked at a renewal"
                );
                unavailable()
            }
        }
    }
}
