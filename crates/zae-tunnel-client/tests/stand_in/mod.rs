//! A stand-in for a deployment, in this process on loopback: the broker's metadata
//! document and calls, API Gateway's check of the token in front of them, and an
//! authorization server that checks what the user pool checks.

// Each test program uses a part of it.
#![allow(dead_code)]

use std::{
    collections::HashMap,
    net::{SocketAddr, UdpSocket},
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU16, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Router,
    http::{HeaderMap, Method, Uri, header},
    response::{IntoResponse, Response},
    serve::Listener,
};
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Semaphore,
    task::JoinHandle,
    time::timeout,
};
use url::{Url, form_urlencoded};

pub const CLIENT_ID: &str = "the-client";

/// The URL of the client ID metadata document that a client names itself with at an
/// issuer of ours, which is its client id there.
pub const CLIENT_DOCUMENT: &str = "https://clients.example/zae-tunnel.json";

/// Where a broker serves RFC 9728's document.
pub const RESOURCE: &str = "/.well-known/oauth-protected-resource";

/// Where an issuer with no path serves RFC 8414's metadata.
pub const METADATA: &str = "/.well-known/oauth-authorization-server";

const INVALID_TARGET: &str =
    "custom scopes requested for resource-binding must be assigned to the resource being requested";

/// The modulus of the user pool's key, as `openssl` prints it.
const POOL_KEY: &str = "qv8jyVfWJJuJnATj8a8dqYeOvUjJ4C-U5HLRWNUvD5KTgSModH_REnKXqmOiJheAtOaDw3Vi9PNOtwxLqrldIJ_MOTg-rhZnG8M5nlV8hyyVMPcGHiuhwrCIr6BW30Xmn6r441iKn2XQfPWKvteQympTVrj7DGPY61fBnmJgk4KiEaBck190OfdRiI_FWvHPJzRyXVAmEEAwh4BvZG0Fpg3_MU0YVH_H3L16RlPMv_kzPRY9sHZY8oWVJyh_X6E08xZ6sxceLGQg1ZYXgKT9vgRRCsXpUbkmw_imJCiDkmP6rsZnJq6kTKcDI9Wc20Uh8xM9_X-dyiWd_F_Ze5BrQw";

/// A deployment. Dropped, it is gone from the network.
pub struct Deployment {
    pub url: String,
    state: Arc<Mutex<State>>,
    server: JoinHandle<()>,
    _sign_out_ports: Vec<UdpSocket>,
}

/// What the deployment knows, and what a test changes about it.
pub struct State {
    url: String,
    /// The broker's own addresses, whose audience its tokens carry.
    pub addresses: Vec<String>,
    /// The identifiers of the user pool's resource servers, each with our scope.
    pub resource_servers: Vec<String>,
    /// Whether a sign-in for a resource is refused, as Cognito refuses it, when its
    /// scope is another resource server's.
    pub refuses_targets: bool,
    /// The metadata document.
    pub document: Value,
    /// RFC 9728's document, where the broker serves one: then its issuer is outside the
    /// deployment, and it serves nothing at the old path.
    pub resource: Option<Value>,
    /// RFC 8414's metadata, where the deployment is an issuer of ours
    /// (`crates/zae-tunnel-issuer/PROTOTYPE.md`): then its endpoints are `/authorize`,
    /// `/token` and `/revoke`, and its tokens are as that issuer's.
    pub metadata: Option<Value>,
    /// The client id that the authorization server takes.
    pub client_id: String,
    /// Why an issuer of ours refuses the person who signs in, where it does.
    pub denies: Option<&'static str>,
    /// What a path answers in place of what it should.
    pub answers: HashMap<&'static str, (u16, &'static str, String)>,
    /// The broker that answers what is asked of sessions, at a URL with no path, and the
    /// token that it takes.
    pub sessions: Option<(String, &'static str)>,
    /// What is changed in the claims of the next access tokens.
    pub claims: Value,
    /// Whether the next access tokens are signed with a key that is not the pool's.
    pub other_key: bool,
    pub expires_in: u64,
    /// Whether a refresh gives a new refresh token and revokes the one it was
    /// given.
    pub rotates: bool,
    pub gives_refresh_token: bool,
    /// What is added to what the token endpoint answers.
    pub token_answer: Value,
    /// A path, and what a request for it waits for, until it is closed.
    pub hold: Option<(&'static str, Arc<Semaphore>)>,
    /// Whether it waits with its answer, when it has done what was asked.
    pub holds_answer: bool,
    /// Whether the deployment is off the network.
    down: bool,
    /// Every path asked for, in order.
    pub asked: Vec<String>,
    /// Every request to the token endpoint, in order.
    pub token_requests: Vec<HashMap<String, String>>,
    /// Every request to the revocation endpoint, in order.
    pub revocations: Vec<HashMap<String, String>>,
    /// Every request for the sign-out page, in order.
    pub logouts: Vec<HashMap<String, String>>,
    /// Every access token given.
    pub access_tokens: Vec<String>,
    /// Every access token a call brought, in order.
    pub brought: Vec<String>,
    /// The refresh tokens that hold.
    pub refresh_tokens: Vec<String>,
    /// The tunnels of whoever signed in, as the broker lists them. One with no `id` is
    /// listed with `id-of-` and its name, the id the program's tests register a tunnel of
    /// that name here with.
    pub tunnels: Vec<Value>,
    /// Every registration code given.
    pub registration_codes: Vec<String>,
    /// The codes that the next registration codes are, in this order, in place of ones it
    /// makes: a device registers with them.
    pub next_codes: Vec<String>,
    /// What a tunnel's device answers the changes that its owner asks of its services from
    /// elsewhere, in order, each as the broker lists it. Once there are none, it answers
    /// nothing, as a device that is offline.
    pub device_answers: Vec<Value>,
    /// Every change asked of a tunnel's services from elsewhere, in order.
    pub service_requests: Vec<Value>,
    /// How many of the next listings of the tunnels fail, as a broker that is briefly
    /// unavailable.
    pub listings_failing: usize,
    /// Whether listings of the tunnels refuse the token, as a sign-in that no longer holds,
    /// while other calls take it.
    pub listings_refuse_the_token: bool,
    codes: HashMap<String, HashMap<String, String>>,
    /// What the sign-in of each refresh token asked for.
    sign_ins: HashMap<String, HashMap<String, String>>,
    made: u32,
}

impl Drop for Deployment {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl Deployment {
    pub async fn start() -> Deployment {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let ports = signed_out_ports();
        let signed_out: Vec<_> = ports
            .iter()
            .map(|socket| format!("http://{}/signed-out", socket.local_addr().unwrap()))
            .collect();
        let state = Arc::new(Mutex::new(State {
            document: json!({
                "client_id": CLIENT_ID,
                "scope": format!("{url}/broker"),
                "post_logout_redirect_uris": signed_out,
                "authorization_server": {
                    "issuer": format!("{url}/us-east-1_Pool"),
                    "authorization_endpoint": format!("{url}/oauth2/authorize"),
                    "token_endpoint": format!("{url}/oauth2/token"),
                    "revocation_endpoint": format!("{url}/oauth2/revoke"),
                    "logout_endpoint": format!("{url}/logout"),
                    "jwks_uri": format!("{url}/us-east-1_Pool/.well-known/jwks.json"),
                    "scopes_supported": [format!("{url}/broker")],
                    "response_types_supported": ["code"],
                    "grant_types_supported": ["authorization_code", "refresh_token"],
                    "token_endpoint_auth_methods_supported": ["none"],
                    "code_challenge_methods_supported": ["S256"],
                    "a_member_of_a_later_release": true,
                },
                "a_member_of_a_later_release": {},
            }),
            resource: None,
            metadata: None,
            client_id: CLIENT_ID.into(),
            denies: None,
            url: url.clone(),
            addresses: vec![url.clone()],
            resource_servers: vec![url.clone()],
            refuses_targets: true,
            answers: HashMap::new(),
            sessions: None,
            claims: json!({}),
            other_key: false,
            expires_in: 3600,
            rotates: false,
            gives_refresh_token: true,
            token_answer: json!({}),
            hold: None,
            holds_answer: false,
            down: false,
            asked: Vec::new(),
            token_requests: Vec::new(),
            revocations: Vec::new(),
            logouts: Vec::new(),
            access_tokens: Vec::new(),
            brought: Vec::new(),
            refresh_tokens: Vec::new(),
            tunnels: Vec::new(),
            registration_codes: Vec::new(),
            next_codes: Vec::new(),
            device_answers: Vec::new(),
            service_requests: Vec::new(),
            listings_failing: 0,
            listings_refuse_the_token: false,
            codes: HashMap::new(),
            sign_ins: HashMap::new(),
            made: 0,
        }));
        let shared = Arc::clone(&state);
        let routes = Router::new().fallback(
            move |method: Method, uri: Uri, headers: HeaderMap, body: String| {
                answer(Arc::clone(&shared), method, uri, headers, body)
            },
        );
        let network = Network(listener, Arc::clone(&state));
        let server = tokio::spawn(async move {
            let _ = axum::serve(network, routes).await;
        });
        Deployment {
            url,
            state,
            server,
            _sign_out_ports: ports,
        }
    }

    /// An issuer of ours, which takes a client ID metadata document's URL as a client id.
    pub async fn start_issuer() -> Deployment {
        let issuer = Deployment::start().await;
        let url = issuer.url.clone();
        {
            let mut state = issuer.state();
            state.client_id = CLIENT_DOCUMENT.into();
            state.metadata = Some(json!({
                "issuer": url,
                "authorization_endpoint": format!("{url}/authorize"),
                "token_endpoint": format!("{url}/token"),
                "revocation_endpoint": format!("{url}/revoke"),
                "jwks_uri": format!("{url}/jwks"),
                "scopes_supported": ["tunnels"],
                "response_types_supported": ["code"],
                "grant_types_supported": ["authorization_code", "refresh_token"],
                "token_endpoint_auth_methods_supported": ["none"],
                "code_challenge_methods_supported": ["S256"],
                "client_id_metadata_document_supported": true,
            }));
        }
        issuer
    }

    /// A broker whose issuer is outside the deployment: it serves RFC 9728's document,
    /// which names the issuer, and nothing at the old path.
    pub async fn start_under(issuer: &Deployment) -> Deployment {
        let broker = Deployment::start().await;
        let url = broker.url.clone();
        broker.state().resource = Some(json!({
            "resource": url,
            "authorization_servers": [issuer.url],
            "scopes_supported": ["tunnels"],
            "bearer_methods_supported": ["header"],
            "zae_tunnel": {"build": "a-build", "addresses": [url]},
            "a_member_of_a_later_release": {},
        }));
        broker
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    /// Takes the deployment off the network. Its port stays taken, so that no other
    /// test's server comes to be there.
    pub fn stop(&self) {
        self.state().down = true;
    }

    /// Makes a path wait, until what this returns is closed.
    pub fn hold(&self, path: &'static str) -> Arc<Semaphore> {
        let hold = Arc::new(Semaphore::new(0));
        self.state().hold = Some((path, Arc::clone(&hold)));
        hold
    }

    /// Waits until a path was asked for so many times.
    pub async fn asked(&self, path: &str, times: usize) {
        let asked = || {
            let state = self.state();
            state.asked.iter().filter(|asked| *asked == path).count()
        };
        let waited = async {
            while asked() < times {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let waited = timeout(Duration::from_secs(20), waited).await;
        waited.unwrap_or_else(|_| panic!("{path} was not asked for {times} times"));
    }
}

/// Each deployment keeps a UDP socket on each sign-out port for its lifetime.
/// Other stand-in processes cannot claim the same number, while the client can
/// still bind TCP there. Stay below the system's ephemeral port range.
fn signed_out_ports() -> Vec<UdpSocket> {
    static NEXT: AtomicU16 = AtomicU16::new(0);
    let start = || {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .subsec_nanos();
        20_000 + ((std::process::id() ^ nanos) % 10_000) as u16
    };
    let _ = NEXT.compare_exchange(0, start(), Ordering::SeqCst, Ordering::SeqCst);
    let mut ports = Vec::new();
    while ports.len() < 3 {
        let port = NEXT.fetch_add(1, Ordering::SeqCst);
        assert!(port < 32_768, "no ports are left for sign-outs");
        let address = ("127.0.0.1", port);
        if let Ok(claim) = UdpSocket::bind(address)
            && std::net::TcpListener::bind(address).is_ok()
        {
            ports.push(claim);
        }
    }
    ports
}

/// The network in front of the deployment.
struct Network(TcpListener, Arc<Mutex<State>>);

impl Listener for Network {
    type Io = TcpStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (TcpStream, SocketAddr) {
        loop {
            if let Ok(accepted) = self.0.accept().await
                && !self.1.lock().unwrap().down
            {
                return accepted;
            }
        }
    }

    fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.0.local_addr()
    }
}

async fn answer(
    state: Arc<Mutex<State>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: String,
) -> Response {
    let (hold, holds_answer) = {
        let mut state = state.lock().unwrap();
        // A client asks every broker for RFC 9728's document first. At a 0.1.x broker,
        // which has none, that is not counted among what was asked, so that what its
        // tests say of the rest stands.
        let probe = uri.path() == RESOURCE
            && state.resource.is_none()
            && !state.answers.contains_key(RESOURCE);
        if !probe {
            state.asked.push(uri.path().to_owned());
        }
        if let Some((status, kind, text)) = state.answers.get(uri.path()) {
            let status = axum::http::StatusCode::from_u16(*status).unwrap();
            let body = text.clone();
            return if status.is_redirection() {
                (status, [(header::LOCATION, text)], body).into_response()
            } else {
                (status, [(header::CONTENT_TYPE, *kind)], body).into_response()
            };
        }
        let hold = state.hold.clone().filter(|(path, _)| uri.path() == *path);
        (hold.map(|(_, hold)| hold), state.holds_answer)
    };
    if let Some(hold) = &hold
        && !holds_answer
    {
        hold.acquire().await.unwrap_err();
    }
    let sessions = state.lock().unwrap().sessions(uri.path(), &headers);
    let answer = match sessions {
        Some((broker, token)) => post(&broker, uri.path(), token, &body).await,
        None => done(&state, method, &uri, &headers, &body),
    };
    if let Some(hold) = &hold
        && holds_answer
    {
        hold.acquire().await.unwrap_err();
    }
    answer
}

/// Does what was asked, and says what came of it.
fn done(
    state: &Mutex<State>,
    method: Method,
    uri: &Uri,
    headers: &HeaderMap,
    body: &str,
) -> Response {
    let mut state = state.lock().unwrap();
    match (method, uri.path()) {
        (Method::GET, RESOURCE) => match &state.resource {
            Some(resource) => json_answer(200, resource),
            None => json_answer(404, &json!({"message": "Not Found"})),
        },
        (Method::GET, METADATA) => match &state.metadata {
            Some(metadata) => json_answer(200, metadata),
            None => json_answer(404, &json!({"message": "Not Found"})),
        },
        (Method::GET, "/.well-known/zae-tunnel") if state.resource.is_some() => {
            json_answer(404, &json!({"message": "Not Found"}))
        }
        (Method::GET, "/.well-known/zae-tunnel") => {
            // The broker's addresses, as it has them now, unless the test says otherwise.
            let mut document = state.document.clone();
            if document.get("addresses").is_none() {
                document["addresses"] = json!(state.addresses);
            }
            json_answer(200, &document)
        }
        (Method::GET, "/us-east-1_Pool/.well-known/jwks.json") => json_answer(
            200,
            &json!({"keys": [
                {"alg": "RS256", "e": "AQAB", "kid": "an-id-tokens", "kty": "RSA", "n": "AQAB", "use": "sig"},
                {"alg": "RS256", "e": "AQAB", "kid": "an-access-tokens", "kty": "RSA", "n": POOL_KEY, "use": "sig"},
            ]}),
        ),
        (Method::GET, "/oauth2/authorize" | "/authorize") => {
            state.authorize(uri.query().unwrap_or_default())
        }
        (Method::POST, "/oauth2/token" | "/token") => state.token(body),
        (Method::POST, "/oauth2/revoke" | "/revoke") => state.revoke(body),
        (Method::GET, "/logout") => state.logout(uri.query().unwrap_or_default()),
        (method, "/tunnels") => state.call(&method, headers, body),
        (Method::POST, "/remove") => state.remove(headers, body),
        (Method::POST, "/services") => state.ask(headers, body),
        _ => json_answer(404, &json!({"message": "Not Found"})),
    }
}

/// What another broker answers.
async fn post(broker: &str, path: &str, token: &str, body: &str) -> Response {
    let host = broker.strip_prefix("http://").unwrap();
    let mut connection = TcpStream::connect(host).await.unwrap();
    let request = format!(
        "POST {path} HTTP/1.1\r\nhost: {host}\r\nauthorization: Bearer {token}\r\n\
         content-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len(),
    );
    connection.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    connection.read_to_string(&mut answer).await.unwrap();
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    json_answer(status, &serde_json::from_str(body).unwrap())
}

fn json_answer(status: u16, body: &Value) -> Response {
    let status = axum::http::StatusCode::from_u16(status).unwrap();
    let kind = [(header::CONTENT_TYPE, "application/json")];
    (status, kind, body.to_string()).into_response()
}

fn oauth_error(error: &str) -> Response {
    json_answer(400, &json!({"error": error}))
}

/// The parameters, each given once.
fn parameters(text: &str) -> HashMap<String, String> {
    let mut parameters = HashMap::new();
    for (name, value) in form_urlencoded::parse(text.as_bytes()) {
        let before = parameters.insert(name.to_string(), value.into_owned());
        assert!(before.is_none(), "{name} is given twice");
    }
    parameters
}

impl State {
    /// The authorization endpoint, where the person has just signed in.
    fn authorize(&mut self, query: &str) -> Response {
        let asked = parameters(query);
        let given = |name: &str| asked.get(name).map(String::as_str).unwrap_or_default();
        let redirect = Url::parse(given("redirect_uri")).ok();
        // What is registered is `http://127.0.0.1/callback`, with any port.
        let registered = redirect.as_ref().is_some_and(|redirect| {
            redirect.port().is_some_and(|port| {
                redirect.as_str() == format!("http://127.0.0.1:{port}/callback")
            })
        });
        if !registered
            || given("client_id") != self.client_id
            || given("response_type") != "code"
            || given("code_challenge_method") != "S256"
            || given("code_challenge").len() != 43
            || given("state").len() < 16
            || asked
                .get("resource")
                .is_some_and(|it| Url::parse(it).is_err())
        {
            return oauth_error("invalid_request");
        }
        let mut to = redirect.unwrap();
        to.query_pairs_mut().append_pair("state", given("state"));
        let server = given("scope").strip_suffix("/broker");
        let server = server.filter(|server| self.resource_servers.iter().any(|it| it == server));
        let ours = self.metadata.is_some();
        let refused = match (server, asked.get("resource")) {
            // An issuer of ours gives its one scope, for the one resource asked for, to
            // a person it admits.
            _ if ours && given("scope") != "tunnels" => Some(("invalid_scope", "")),
            (_, None) if ours => Some(("invalid_target", "no resource was asked for")),
            _ if ours => self.denies.map(|why| ("access_denied", why)),
            (None, _) => Some(("invalid_scope", "")),
            // As Cognito has it (measured on 2026-12-03).
            (Some(server), Some(resource)) if self.refuses_targets && server != resource => {
                Some(("invalid_target", INVALID_TARGET))
            }
            _ => None,
        };
        if let Some((error, description)) = refused {
            to.query_pairs_mut()
                .append_pair("error", error)
                .append_pair("error_description", description);
        } else {
            self.made += 1;
            let code = format!("code-{}", self.made);
            to.query_pairs_mut().append_pair("code", &code);
            self.codes.insert(code, asked);
        }
        (
            axum::http::StatusCode::FOUND,
            [(header::LOCATION, to.to_string())],
        )
            .into_response()
    }

    fn token(&mut self, body: &str) -> Response {
        let asked = parameters(body);
        self.token_requests.push(asked.clone());
        let given = |name: &str| asked.get(name).map(String::as_str).unwrap_or_default();
        if given("client_id") != self.client_id {
            return oauth_error("invalid_client");
        }
        match given("grant_type") {
            "authorization_code" => {
                let Some(code) = self.codes.remove(given("code")) else {
                    return oauth_error("invalid_grant");
                };
                let challenge =
                    BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(given("code_verifier")));
                if challenge != code["code_challenge"]
                    || given("redirect_uri") != code["redirect_uri"]
                {
                    return oauth_error("invalid_grant");
                }
                let refresh_token = self.gives_refresh_token;
                let refresh_token = refresh_token.then(|| self.refresh_token(&code));
                self.tokens(refresh_token, &code)
            }
            "refresh_token" => {
                let held = self.refresh_tokens.iter();
                let Some(place) = held.clone().position(|held| held == given("refresh_token"))
                else {
                    return oauth_error("invalid_grant");
                };
                // What the sign-in was for, a renewal is for too.
                let sign_in = self.sign_ins[given("refresh_token")].clone();
                let refresh_token = self.rotates.then(|| {
                    self.refresh_tokens.remove(place);
                    self.refresh_token(&sign_in)
                });
                self.tokens(refresh_token, &sign_in)
            }
            _ => oauth_error("unsupported_grant_type"),
        }
    }

    /// The revocation endpoint. A token that does not hold is no error (RFC 7009,
    /// section 2.2).
    fn revoke(&mut self, body: &str) -> Response {
        let asked = parameters(body);
        self.revocations.push(asked.clone());
        if asked.get("client_id") != Some(&self.client_id) {
            return oauth_error("invalid_client");
        }
        let Some(token) = asked.get("token") else {
            return oauth_error("invalid_request");
        };
        self.refresh_tokens.retain(|held| held != token);
        ().into_response()
    }

    /// The sign-out page, which sends the browser back only to a sign-out URL as it is
    /// registered, port and all, with nothing added, and otherwise to a page that says
    /// "Invalid request", as Cognito does
    /// (`docs/research/2026-12-05-ending-a-cognito-browser-session.md`, "Measured on the
    /// test deployment").
    fn logout(&mut self, query: &str) -> Response {
        let asked = parameters(query);
        self.logouts.push(asked.clone());
        let registered = self.document["post_logout_redirect_uris"].as_array();
        let back = asked.get("logout_uri").filter(|back| {
            registered.is_some_and(|registered| registered.iter().any(|it| it == *back))
        });
        match back {
            Some(back) if asked.get("client_id").map(String::as_str) == Some(CLIENT_ID) => (
                axum::http::StatusCode::FOUND,
                [(header::LOCATION, back.clone())],
            )
                .into_response(),
            _ => (axum::http::StatusCode::BAD_REQUEST, "Invalid request").into_response(),
        }
    }

    /// Who answers a call that is about sessions, once API Gateway took its token.
    fn sessions(&mut self, path: &str, headers: &HeaderMap) -> Option<(String, &'static str)> {
        let sessions = self.sessions.clone()?;
        let calls = ["/check", "/sessions", "/grants", "/resume", "/terminate"];
        let is_one = calls.contains(&path);
        (is_one && self.lets_in(headers)).then_some(sessions)
    }

    /// Whether API Gateway lets a call to the broker past.
    fn lets_in(&mut self, headers: &HeaderMap) -> bool {
        let token = headers.get(header::AUTHORIZATION);
        let token = token.and_then(|token| token.to_str().ok()?.strip_prefix("Bearer "));
        self.brought.extend(token.map(str::to_owned));
        token.is_some_and(|token| self.takes(token))
    }

    /// A call to the broker.
    fn call(&mut self, method: &Method, headers: &HeaderMap, body: &str) -> Response {
        if !self.lets_in(headers) {
            return json_answer(401, &json!({"message": "Unauthorized"}));
        }
        match *method {
            Method::GET if self.listings_refuse_the_token => {
                json_answer(401, &json!({"message": "Unauthorized"}))
            }
            Method::GET if self.listings_failing > 0 => {
                self.listings_failing -= 1;
                json_answer(503, &json!({"message": "Service Unavailable"}))
            }
            Method::GET => {
                let mut tunnels = self.tunnels.clone();
                for tunnel in &mut tunnels {
                    if tunnel.get("id").is_none() {
                        tunnel["id"] = json!(format!("id-of-{}", tunnel["name"].as_str().unwrap()));
                    }
                }
                json_answer(200, &json!({"tunnels": tunnels, "more": 1}))
            }
            Method::POST => {
                let kind = headers.get(header::CONTENT_TYPE);
                assert_eq!(kind.unwrap(), "application/json");
                let body: Value = serde_json::from_str(body).unwrap();
                if self.tunnels.iter().any(|held| held["name"] == body["name"]) {
                    let message = "you already have that tunnel";
                    let refused = json!({"error": "name_taken", "message": message});
                    return json_answer(409, &refused);
                }
                self.made += 1;
                let code = match self.next_codes.is_empty() {
                    true => format!("zt1_code-{}", self.made),
                    false => self.next_codes.remove(0),
                };
                self.registration_codes.push(code.clone());
                let tunnel = json!({"name": body["name"], "code_expires_in": 600, "services": []});
                self.tunnels.push(tunnel);
                let answer =
                    json!({"name": body["name"], "code": code, "expires_in": 600, "more": 1});
                json_answer(201, &answer)
            }
            _ => json_answer(
                404,
                &json!({"error": "not_found", "message": "no such call"}),
            ),
        }
    }

    /// Removes a tunnel of the person's.
    fn remove(&mut self, headers: &HeaderMap, body: &str) -> Response {
        if !self.lets_in(headers) {
            return json_answer(401, &json!({"message": "Unauthorized"}));
        }
        let body: Value = serde_json::from_str(body).unwrap();
        let held = self
            .tunnels
            .iter()
            .position(|it| it["name"] == body["tunnel"]);
        let Some(held) = held else {
            let message = format!(
                "you have no tunnel named {}",
                body["tunnel"].as_str().unwrap()
            );
            let refused = json!({"error": "no_such_tunnel", "message": message});
            return json_answer(404, &refused);
        };
        self.tunnels.remove(held);
        json_answer(200, &json!({"tunnel": body["tunnel"], "more": 1}))
    }

    /// Keeps a change that the owner asks of a tunnel's services, which its device answers
    /// at once with the next of `device_answers`, if there is one.
    fn ask(&mut self, headers: &HeaderMap, body: &str) -> Response {
        if !self.lets_in(headers) {
            return json_answer(401, &json!({"message": "Unauthorized"}));
        }
        let body: Value = serde_json::from_str(body).unwrap();
        self.service_requests.push(body.clone());
        let held = self
            .tunnels
            .iter()
            .position(|it| it["name"] == body["tunnel"]);
        let Some(held) = held else {
            let message = format!(
                "you have no tunnel named {}",
                body["tunnel"].as_str().unwrap()
            );
            let refused = json!({"error": "no_such_tunnel", "message": message});
            return json_answer(404, &refused);
        };
        self.made += 1;
        let mut asked = body.clone();
        asked["id"] = json!(format!("asked-{}", self.made));
        let answer = asked.clone();
        asked.as_object_mut().unwrap().remove("tunnel");
        let tunnel = &mut self.tunnels[held];
        if !self.device_answers.is_empty() {
            let answered = self.device_answers.remove(0);
            if answered["outcome"] == "taken" {
                let mut service = asked.clone();
                for member in ["id", "change"] {
                    service.as_object_mut().unwrap().remove(member);
                }
                service["added"] = json!("elsewhere");
                let services = tunnel["services"].as_array_mut().unwrap();
                // Another target, or none, takes the place of the one it had.
                if asked["change"] != "add" {
                    services.retain(|it| it["name"] != asked["name"]);
                }
                if asked["change"] != "remove" {
                    services.push(service);
                }
                services.sort_by_key(|it| it["name"].as_str().unwrap().to_owned());
            }
            asked["answer"] = answered;
        }
        if tunnel.get("asked").is_none() {
            tunnel["asked"] = json!([]);
        }
        tunnel["asked"].as_array_mut().unwrap().push(asked);
        json_answer(202, &answer)
    }

    /// Whether the pool made the token, for one of the broker's addresses. One that
    /// a test made up has no claims, and is an app's own.
    fn takes(&self, token: &str) -> bool {
        let given = self.access_tokens.iter().any(|held| held == token);
        given
            && token.split('.').nth(1).is_none_or(|claims| {
                let claims = BASE64_URL_SAFE_NO_PAD.decode(claims).unwrap();
                let claims: Value = serde_json::from_slice(&claims).unwrap();
                let audience = claims["aud"].as_str();
                audience.is_some_and(|audience| self.addresses.iter().any(|own| own == audience))
            })
    }

    fn refresh_token(&mut self, sign_in: &HashMap<String, String>) -> String {
        self.made += 1;
        let token = format!("refresh-token-{}", self.made);
        self.sign_ins.insert(token.clone(), sign_in.clone());
        self.refresh_tokens.push(token.clone());
        token
    }

    fn tokens(
        &mut self,
        refresh_token: Option<String>,
        sign_in: &HashMap<String, String>,
    ) -> Response {
        let mut answer = json!({
            "access_token": self.access_token(sign_in),
            "expires_in": self.expires_in,
            "token_type": "Bearer",
        });
        if let Some(token) = refresh_token {
            answer["refresh_token"] = token.into();
        }
        merge(&mut answer, &self.token_answer);
        json_answer(200, &answer)
    }

    /// An access token as the user pool makes one for what a sign-in asked for.
    fn access_token(&mut self, sign_in: &HashMap<String, String>) -> String {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let now = now.as_secs();
        self.made += 1;
        let mut claims = json!({
            "sub": "11111111-2222-3333-4444-555555555555",
            "token_use": "access",
            "scope": sign_in["scope"],
            "auth_time": now,
            "iss": format!("{}/us-east-1_Pool", self.url),
            "exp": now + self.expires_in,
            "iat": now,
            "version": 2,
            "jti": format!("token-{}", self.made),
            "client_id": CLIENT_ID,
            "username": "a-person",
        });
        if let Some(resource) = sign_in.get("resource") {
            claims["aud"] = json!(resource);
        }
        if self.metadata.is_some() {
            // An issuer of ours: no `client_id`, no `token_use` and no name.
            claims = json!({
                "iss": self.url,
                "aud": sign_in["resource"],
                "sub": "github:1234",
                "scope": sign_in["scope"],
                "exp": now + self.expires_in,
                "iat": now,
                "jti": format!("token-{}", self.made),
            });
        }
        merge(&mut claims, &self.claims);
        let key = if self.other_key {
            OTHER_KEY_FILE
        } else {
            POOL_KEY_FILE
        };
        let header = Header {
            typ: Some(
                if self.metadata.is_some() {
                    "at+jwt"
                } else {
                    "JWT"
                }
                .into(),
            ),
            kid: Some("an-access-tokens".into()),
            ..Header::new(Algorithm::RS256)
        };
        let key = EncodingKey::from_rsa_der(key);
        let token = jsonwebtoken::encode(&header, &claims, &key).unwrap();
        self.access_tokens.push(token.clone());
        token
    }
}

const POOL_KEY_FILE: &[u8] = include_bytes!("pool-key.der");
const OTHER_KEY_FILE: &[u8] = include_bytes!("other-key.der");

/// Sets each member of `changes`, and takes out those that are null.
pub fn merge(object: &mut Value, changes: &Value) {
    let object = object.as_object_mut().unwrap();
    for (name, value) in changes.as_object().unwrap() {
        match value {
            Value::Null => object.remove(name),
            value => object.insert(name.clone(), value.clone()),
        };
    }
}

/// What a page answered.
#[derive(Debug)]
pub struct Page {
    pub status: u16,
    pub location: Option<String>,
    pub text: String,
}

/// Asks for a page as a browser does, with no cache and no cookies.
pub async fn get(url: &str) -> Page {
    try_get(url).await.unwrap()
}

pub async fn try_get(url: &str) -> std::io::Result<Page> {
    try_get_with(url, &[]).await
}

/// Asks for a page with these headers too, as a browser sends them for what it loads.
pub async fn get_with(url: &str, headers: &[(&str, &str)]) -> Page {
    try_get_with(url, headers).await.unwrap()
}

async fn try_get_with(url: &str, headers: &[(&str, &str)]) -> std::io::Result<Page> {
    let url = Url::parse(url).unwrap();
    let (host, port) = (url.host_str().unwrap(), url.port().unwrap());
    let mut stream = TcpStream::connect((host, port)).await?;
    let path = &url[url::Position::BeforePath..];
    let headers: String = (headers.iter())
        .map(|(name, value)| format!("{name}: {value}\r\n"))
        .collect();
    let request =
        format!("GET {path} HTTP/1.1\r\nhost: {host}:{port}\r\n{headers}connection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await?;
    let cut_off = std::io::ErrorKind::UnexpectedEof;
    let (head, text) = answer.split_once("\r\n\r\n").ok_or(cut_off)?;
    let location = head.lines().find_map(|line| {
        let (name, value) = line.split_once(": ")?;
        name.eq_ignore_ascii_case("location")
            .then(|| value.to_owned())
    });
    Ok(Page {
        status: head.split(' ').nth(1).unwrap().parse().unwrap(),
        location,
        text: text.to_owned(),
    })
}

/// Signs in at the address as a person at a browser does, and returns where the
/// browser is sent.
pub async fn sign_in_at(address: &str) -> String {
    let page = get(address).await;
    page.location.clone().unwrap_or_else(|| panic!("{page:?}"))
}

/// Goes to the sign-out page as a browser does, and to where it is sent back, and
/// returns the page there.
pub async fn sign_out_at(address: &str) -> Page {
    let page = get(address).await;
    let back = page.location.clone().unwrap_or_else(|| panic!("{page:?}"));
    get(&back).await
}

/// Every file under the folder, with what it holds.
pub fn files(folder: &Path) -> Vec<(std::path::PathBuf, String)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            let text = std::fs::read_to_string(&path).unwrap();
            found.push((path, text));
        }
    }
    found
}
