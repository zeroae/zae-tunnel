//! The issuer: it signs the tokens a broker takes, and admits people to a broker by
//! GitHub organisation and team. OAuth's server side is `oauth-as`, pinned in the
//! workspace's manifest; what is ours stands in front of it.

use std::{sync::Arc, time::Duration};

use aws_types::SdkConfig;
use http::{HeaderValue, Method, StatusCode, header};
use lambda_http::{Body, Response};
use oauth_as::{
    Client, ClientAuth, ClientId, GrantType, ScopeSet,
    http::{AuthorizationService, ServiceBuilder},
    jwt::{AccessTokenFormat, JwtConfig},
    server::{AuthorizationServer, ServerConfig, SystemClock},
};
use url::form_urlencoded;

mod admission;
pub mod documents;
mod exchange;
pub mod github;
pub mod keys;
mod pages;
pub mod renewal;
pub mod setup;
mod sign_in;
pub mod store;
pub mod variables;
mod webhook;

use github::GitHub;
use keys::{Key, TokenKey};
use store::Store;

/// The one scope: calling a broker.
pub const SCOPE: &str = "tunnels";

/// What the construct gives the issuer.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    /// The issuer's address: its `iss`, and where its metadata says it serves.
    pub address: String,
    /// The table it keeps its records in.
    pub table: String,
    /// The KMS keys of its tokens: the first signs, and the public halves of the others
    /// stay published.
    pub token_keys: Vec<String>,
    /// The GitHub App it signs people in as. With none it signs nobody in.
    pub github: Option<github::App>,
    /// The clients it takes, and no other.
    pub clients: Clients,
    /// For tests on loopback alone: where the documents of one origin are fetched from.
    #[doc(hidden)]
    pub documents_from: Option<documents::StandIn>,
    /// Who it admits to each broker it gives tokens for. A broker with no entry gets no
    /// token.
    pub admissions: Vec<Admission>,
    /// How long a sign-in and its access tokens last.
    pub lives: Lives,
    /// The registration of the App, for an issuer that has none yet. With an App it is
    /// ignored: an issuer that has one registers none.
    pub setup: Option<setup::Setup>,
    /// A configured App's webhook secret parameter, only for signed GitHub pings.
    pub webhook_secret_parameter: Option<String>,
    /// The origins of the pages that may read the metadata and call the token and
    /// revocation endpoints, each as a browser writes it in `Origin`.
    pub page_origins: Vec<String>,
}

/// How long a sign-in and an access token last (spec #360, decision 25).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lives {
    /// From the sign-in at GitHub, whatever was renewed in between.
    pub sign_in: Duration,
    pub access_token: Duration,
}

impl Default for Lives {
    fn default() -> Lives {
        Lives {
            sign_in: Duration::from_hours(8),
            access_token: Duration::from_mins(5),
        }
    }
}

/// The clients an issuer takes: only those its operator lists, each exactly, with no
/// prefix, pattern or implied privilege (spec #360, decision 26). With none listed it takes
/// no client.
#[derive(Clone, Debug, Default)]
pub struct Clients {
    /// Registered beforehand, each by its exact id.
    pub registered: Vec<Registered>,
    /// The exact addresses of client documents.
    pub documents: Vec<String>,
}

impl Clients {
    fn registers(&self, client: &str) -> bool {
        self.registered.iter().any(|r| r.client_id == client)
    }

    /// Whether the operator lists the client of this id.
    fn lists(&self, client: &str) -> bool {
        self.registers(client) || self.documents.iter().any(|address| address == client)
    }

    /// Whether the client of this id is a listed document's, and fetched from it. A
    /// client registered beforehand is not, whatever its id.
    fn document(&self, client: &str) -> bool {
        self.lists(client) && !self.registers(client)
    }
}

/// A client registered beforehand: its id, and the redirects it may be sent back to.
#[derive(Clone, Debug)]
pub struct Registered {
    pub client_id: String,
    pub redirect_uris: Vec<String>,
}

/// A broker's policy: who may have a token for it (spec #360, decision 19).
#[derive(Clone, Debug)]
pub struct Admission {
    /// Every address of the broker. Each is a resource a client may ask for, and a token
    /// names the one asked for in `aud`.
    pub addresses: Vec<String>,
    /// The organisation's login.
    pub organization: String,
    pub teams: Teams,
}

/// Who of the organisation a policy admits.
#[derive(Clone, Debug)]
pub enum Teams {
    /// A member of any of these teams. With none, nobody.
    Of(Vec<Team>),
    /// Every member of the organisation: said so in as many words, and never read from a
    /// list of teams that is empty.
    WholeOrganization,
}

/// A team, written by its name and enforced by GitHub's id (spec #360, decision 20).
#[derive(Clone, Debug)]
pub struct Team {
    /// The team's name in the organisation, as GitHub writes it in a URL.
    pub name: String,
    /// The id of the team the name means, where the operator writes it: it wins over the
    /// id the issuer kept when the name first resolved. The crate's README says when to.
    pub id: Option<u64>,
}

impl Team {
    pub fn named(name: &str) -> Team {
        Team {
            name: name.to_owned(),
            id: None,
        }
    }
}

/// The grants the issuer takes. The library offers more, which the issuer refuses.
const GRANTS: [&str; 2] = ["authorization_code", "refresh_token"];

/// What the library's metadata says that this issuer serves as the library serves it.
/// Every other member is left out, so that a member a later version of the library adds
/// is not offered before someone has decided that the issuer serves it.
const SERVED: [&str; 11] = [
    "issuer",
    "authorization_endpoint",
    "token_endpoint",
    "jwks_uri",
    "revocation_endpoint",
    "scopes_supported",
    "response_types_supported",
    "response_modes_supported",
    "code_challenge_methods_supported",
    "authorization_response_iss_parameter_supported",
    // From the library's `cimd` setting, which the issuer always gives.
    "client_id_metadata_document_supported",
];

type Server = AuthorizationServer<Store, SystemClock>;

pub struct Issuer {
    /// Its address, with no `/` at the end.
    address: String,
    server: Arc<Server>,
    service: AuthorizationService<Store, SystemClock>,
    store: Store,
    /// The metadata, at both paths.
    metadata: String,
    /// GitHub, as the App. With none, the issuer signs nobody in.
    github: Option<GitHub>,
    clients: Clients,
    documents: documents::Documents,
    admissions: Vec<Admission>,
    lives: Lives,
    page_origins: Vec<String>,
    /// The registration of the App, while the issuer has none.
    registering: Option<setup::Registering>,
    webhook: Option<webhook::Webhook>,
}

/// The library's metadata, rewritten to say only what the issuer serves: no device
/// authorization or registration endpoint, no client secret, no grant it refuses
/// (spec #360, decision 16).
fn metadata(server: &Server) -> Result<String, String> {
    let library = serde_json::to_value(server.metadata()).map_err(|error| error.to_string())?;
    let serde_json::Value::Object(library) = library else {
        return Err("the library's metadata is no object".into());
    };
    let mut ours: serde_json::Map<_, _> = library
        .into_iter()
        .filter(|(member, _)| SERVED.contains(&member.as_str()))
        .collect();
    ours.insert("grant_types_supported".into(), GRANTS.into());
    // Public clients alone: a person's machine or page holds no secret.
    ours.insert(
        "token_endpoint_auth_methods_supported".into(),
        ["none"].into(),
    );
    Ok(serde_json::Value::Object(ours).to_string())
}

/// OAuth's error at the token endpoint (RFC 6749, section 5.2).
fn token_error(status: StatusCode, error: &str, description: &str) -> Response<Body> {
    let body = serde_json::json!({"error": error, "error_description": description});
    let mut answer = Response::new(Body::Text(body.to_string()));
    *answer.status_mut() = status;
    let headers = answer.headers_mut();
    let json = HeaderValue::from_static("application/json");
    headers.insert(header::CONTENT_TYPE, json);
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    answer
}

fn page(status: StatusCode, text: &str) -> Response<Body> {
    let mut answer = Response::new(Body::Text(format!("{text}\n")));
    *answer.status_mut() = status;
    let plain = HeaderValue::from_static("text/plain; charset=utf-8");
    answer.headers_mut().insert(header::CONTENT_TYPE, plain);
    answer
}

impl Issuer {
    pub async fn new(aws: &SdkConfig, settings: Settings) -> Result<Issuer, String> {
        let address = settings.address.trim_end_matches('/').to_owned();
        let kms = aws_sdk_kms::Client::new(aws);
        let mut keys = Vec::new();
        for id in &settings.token_keys {
            keys.push(TokenKey::read(Key::new(kms.clone(), id)).await?);
        }
        // Built so that the first key signs and the rest are retired.
        keys.reverse();
        let mut keys = keys.into_iter();
        let oldest = keys.next().ok_or("no token key")?;
        // The library signs a token that names no resource for this audience. No broker has
        // this address, so such a token is for nobody.
        let mut tokens = JwtConfig::new(oldest, format!("{address}/no-resource"));
        for key in keys {
            tokens = tokens.rotate_to(key);
        }
        // The second address is the device grant's page, which the library asks for and the
        // issuer neither serves nor names.
        let mut config = ServerConfig::new(address.clone(), format!("{address}/device"));
        config.jwks_uri = Some(format!("{address}/jwks"));
        config.scopes_supported = Some(vec![SCOPE.to_owned()]);
        // The issuer takes a client document at an address its operator lists, and fetches it
        // itself (`documents`).
        config.cimd = Some(Box::new(documents::policy()));
        // Always a list: with none the library signs a token for any address a client
        // names. With no broker admitted the list is empty, and the library refuses every
        // resource (tests/refusals.rs).
        let admitted = settings.admissions.iter();
        let admitted = admitted.flat_map(|admission| &admission.addresses);
        config.allowed_resources = Some(admitted.map(|address| address.as_str().into()).collect());
        config.access_token_format = AccessTokenFormat::Jwt(Box::new(tokens));
        config.access_token_ttl = settings.lives.access_token;
        // Every refresh token of a sign-in ends with the sign-in: the library carries the
        // end of the first to each it gives at a renewal.
        config.refresh_token_ttl = Some(settings.lives.sign_in);
        // A renewal that failed after GitHub was asked, at signing, spends nothing.
        config.refresh_retry_window = renewal::RETRY;
        let store = Store::new(aws_sdk_dynamodb::Client::new(aws), settings.table);
        let server = Arc::new(AuthorizationServer::new(config, store.clone()));
        for registered in &settings.clients.registered {
            let scopes = ScopeSet::parse(SCOPE).expect("a scope");
            let client = Client {
                client_id: ClientId::new(&registered.client_id),
                auth: ClientAuth::Public,
                grant_types: vec![GrantType::AuthorizationCode, GrantType::RefreshToken],
                redirect_uris: registered.redirect_uris.clone(),
                allowed_scopes: scopes,
                default_scopes: ScopeSet::empty(),
                name: None,
                registration: None,
            };
            let put = server.register_client(client).await;
            put.map_err(|error| format!("a registered client: {error}"))?;
        }
        let service = ServiceBuilder::new(Arc::clone(&server)).build();
        let service = service.map_err(|error| format!("the service: {error}"))?;
        let metadata = metadata(&server)?;
        let parameter = if settings.github.is_some() {
            settings.webhook_secret_parameter
        } else {
            settings
                .setup
                .as_ref()
                .map(|setup| webhook::parameter(&setup.parameter))
        };
        let webhook = parameter.map(|parameter| webhook::Webhook {
            ssm: aws_sdk_ssm::Client::new(aws),
            parameter,
        });
        let registering = match settings.setup {
            Some(setup) if settings.github.is_none() => Some(setup::Registering::new(aws, setup)?),
            _ => None,
        };
        let github = match settings.github {
            Some(app) => {
                let key = Key::new(kms, &app.key);
                Some(GitHub::new(app, key)?)
            }
            None => None,
        };
        Ok(Issuer {
            address,
            server,
            service,
            store,
            metadata,
            github,
            clients: settings.clients,
            documents: documents::Documents::new(settings.documents_from)?,
            admissions: settings.admissions,
            lives: settings.lives,
            page_origins: settings.page_origins,
            registering,
            webhook,
        })
    }

    /// The policy of the broker that has `resource` among its addresses.
    fn admission(&self, resource: &str) -> Option<&Admission> {
        let mut admissions = self.admissions.iter();
        admissions.find(|admission| {
            admission
                .addresses
                .iter()
                .any(|address| address == resource)
        })
    }

    /// Answers one request.
    pub async fn handle(&self, request: lambda_http::Request) -> Response<Body> {
        let Some((method, origin)) = self.page(&request) else {
            return self.answer(request).await;
        };
        let origin = origin.cloned();
        if let Some(origin) = &origin
            && Issuer::is_preflight(&request)
        {
            return Issuer::preflight(origin, method);
        }
        let mut answer = self.answer(request).await;
        Issuer::for_page(origin.as_ref(), &mut answer);
        answer
    }

    async fn answer(&self, request: lambda_http::Request) -> Response<Body> {
        match (request.method(), request.uri().path()) {
            (&Method::POST, webhook::PATH) => match &self.webhook {
                Some(webhook) => webhook.ping(&request).await,
                None => page(StatusCode::NOT_FOUND, "Not found."),
            },
            // The registration of the App, while the issuer has none. Otherwise, and by any
            // other method, its paths are not found (#418).
            (method, path @ (setup::PAGE | setup::CALLBACK)) => {
                let Some(registering) = self.registering.as_ref().filter(|_| method == Method::GET)
                else {
                    return page(StatusCode::NOT_FOUND, "Not found.");
                };
                let cookies = request.headers().get_all(header::COOKIE).iter();
                let cookies: Vec<_> = cookies.filter_map(|c| c.to_str().ok()).collect();
                let cookies = cookies.join("; ");
                let query = request.uri().query().unwrap_or_default();
                if path == setup::PAGE {
                    self.setup_page(registering, query, &cookies).await
                } else {
                    self.setup_callback(registering, query, &cookies).await
                }
            }
            (
                &Method::GET,
                "/.well-known/oauth-authorization-server" | "/.well-known/openid-configuration",
            ) => {
                let mut answer = Response::new(Body::Text(self.metadata.clone()));
                let json = HeaderValue::from_static("application/json");
                answer.headers_mut().insert(header::CONTENT_TYPE, json);
                answer
            }
            // RFC 7009's revocation, for signing out (spec #360, decision 10).
            (&Method::GET, "/jwks") | (&Method::POST, "/revoke") => self.library(request).await,
            (&Method::GET, "/authorize") if self.github.is_some() => {
                self.authorize(request.uri().query().unwrap_or_default())
                    .await
            }
            (&Method::GET, sign_in::CALLBACK) if self.github.is_some() => {
                let cookies = request.headers().get_all(header::COOKIE).iter();
                let cookies: Vec<_> = cookies.filter_map(|c| c.to_str().ok()).collect();
                let query = request.uri().query().unwrap_or_default();
                self.callback(query, &cookies.join("; ")).await
            }
            (&Method::GET, "/authorize") => {
                // A deployment comes up with its issuer first, before a GitHub App can be
                // registered for its address (spec #360, decision 36). Until there is one it
                // signs nobody in, and answers the browser itself: a redirect would go to an
                // address no client was checked for.
                tracing::warn!(
                    "an authorization request was refused: the issuer has no GitHub App"
                );
                let why = "This issuer has no GitHub App yet, and signs nobody in until its operator sets one.";
                page(StatusCode::SERVICE_UNAVAILABLE, why)
            }
            (&Method::POST, "/token") => {
                // RFC 6749 section 3.2: no parameter more than once. The library takes the
                // first of a repeated one, where the checks below would read none, and a
                // renewal or a code exchange would go on without GitHub being asked
                // (tests/renewal.rs, tests/exchange.rs).
                let form: Vec<_> = form_urlencoded::parse(request.body()).collect();
                let mut names: Vec<_> = form.iter().map(|(name, _)| name).collect();
                names.sort();
                if names.windows(2).any(|pair| pair[0] == pair[1]) {
                    let why = "a parameter was sent more than once";
                    return token_error(StatusCode::BAD_REQUEST, "invalid_request", why);
                }
                // The library would go on to a grant this issuer does not offer, the client
                // credentials grant among them: it is refused before the library sees it.
                let form = form_urlencoded::parse(request.body());
                let mut grants = form.filter(|(name, _)| name == "grant_type");
                if grants.any(|(_, grant)| !GRANTS.contains(&grant.as_ref())) {
                    let why = "this issuer takes the authorization code and refresh token grants";
                    return token_error(StatusCode::BAD_REQUEST, "unsupported_grant_type", why);
                }
                // The library takes any client its table holds, one that an earlier
                // configuration listed among them (tests/clients.rs).
                let form = form_urlencoded::parse(request.body());
                let mut named = form.filter(|(name, _)| name == "client_id");
                let client = match (named.next(), named.next()) {
                    (Some((_, client)), None) => Some(client),
                    _ => None,
                };
                if !client
                    .as_ref()
                    .is_some_and(|client| self.clients.lists(client))
                {
                    tracing::warn!(?client, "a token request named a client not taken");
                    let why = "this issuer does not take this client";
                    return token_error(StatusCode::BAD_REQUEST, "invalid_client", why);
                }
                if let Some(refusal) = self.renewal(request.body()).await {
                    return refusal;
                }
                if let Some(refusal) = self.exchange(request.body()).await {
                    return refusal;
                }
                self.library(request).await
            }
            _ => page(StatusCode::NOT_FOUND, "Unknown endpoint"),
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
}
