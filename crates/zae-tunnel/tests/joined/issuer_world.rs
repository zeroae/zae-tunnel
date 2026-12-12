//! The joined world at the issuer that ships (spec #360, Testing Decisions, "The joined
//! world"): the issuer of `crates/zae-tunnel-issuer`, as its own tests run it on AWS's
//! emulator on loopback, with the stand-in for GitHub and the stand-in site of client
//! documents; and brokers that take its tokens, each behind a stand-in for API Gateway's
//! JWT authorizer. The command line's joined tests take it in (`issuer.rs`), and the
//! program `examples/issuer.rs` serves it to the page's tests in a browser. It runs on
//! Linux alone, where the emulator does.
//!
//! The stand-in for API Gateway checks a token as the authorizer is configured to
//! (`packages/zae-tunnel-cdk/src/broker.ts`): its signature by a key the issuer publishes at
//! the `jwks_uri` of its OpenID configuration, `iss`, `aud` among the broker's addresses,
//! `exp`, and the scope `tunnels`. That it is AWS's authorizer that refuses a token for
//! another broker, before the broker's code acts, no test here shows: AWS's emulator
//! verifies no signature, so that rests on the live run (spec #360, "The emulator's
//! limit").

// Each program that takes it in uses a part of it.
#![allow(dead_code)]

#[path = "../../../zae-tunnel-issuer/tests/world/mod.rs"]
pub mod issuer;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
};

use axum::{
    Router,
    extract::State,
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use issuer::{
    ORGANIZATION, Running, TEAM,
    documents::{Served, document},
};
use serde_json::{Value, json};
use url::Url;
use zae_tunnel_issuer::{Admission, Clients, Team, Teams, documents::StandIn};

pub use issuer::{ALICE, BOB, CAROL};

/// A member of both teams.
pub const DANA: u64 = 1004;
/// The team of the second broker, of [`ORGANIZATION`], and its id at GitHub. [`TEAM`] is
/// the first broker's, and its id is [`FIRST_TEAM`].
pub const SECOND_TEAM: &str = "lab-people";
pub const SECOND_TEAM_ID: u64 = 502;
pub const FIRST_TEAM: u64 = 501;

/// The command line's own client document, as the repository publishes it at its address
/// (spec #360, decision 56).
pub const COMMAND_LINE_DOCUMENT: &str = include_str!("../../../../site-root/oauth/cli.json");

/// The issuer, the stand-in for GitHub, and the brokers that take the issuer's tokens.
pub struct World {
    pub issuer: Running,
    pub brokers: Vec<Broker>,
}

impl World {
    /// The issuer with its GitHub App, which takes no client and admits nobody yet.
    /// [`ALICE`] is on [`TEAM`], [`DANA`] on it and on [`SECOND_TEAM`], [`BOB`] in the
    /// organisation alone and [`CAROL`] outside it.
    pub async fn start() -> World {
        let issuer = Running::with_github_and(|settings| {
            settings.admissions.clear();
            settings.clients = Clients::default();
            settings.documents_from = None;
        })
        .await;
        let github = issuer.github();
        github.person(DANA, "dana");
        github.team(ORGANIZATION, SECOND_TEAM_ID, SECOND_TEAM, &[DANA]);
        put_on(&issuer, FIRST_TEAM, DANA);
        World {
            issuer,
            brokers: Vec::new(),
        }
    }

    /// The issuer and the command line's client document, as an operator lists it, with
    /// a broker that admits [`TEAM`].
    pub async fn for_the_command_line() -> World {
        let mut world = World::start().await;
        let document: Value = serde_json::from_str(COMMAND_LINE_DOCUMENT).unwrap();
        world
            .list_document(document["client_id"].as_str().unwrap(), &document)
            .await;
        world.broker(TEAM).await;
        world
    }

    /// A broker at the issuer, which the issuer admits the members of `team` to.
    pub async fn broker(&mut self, team: &str) -> &Broker {
        let broker = Broker::start(&self.issuer.address).await;
        broker.state().page_origins = self.issuer.settings.page_origins.clone();
        let address = broker.address.clone();
        self.issuer
            .configure(|settings| {
                settings.admissions.push(Admission {
                    addresses: vec![address],
                    organization: ORGANIZATION.to_owned(),
                    teams: Teams::Of(vec![Team::named(team)]),
                })
            })
            .await;
        self.brokers.push(broker);
        self.brokers.last().unwrap()
    }

    /// Lists a client document at the issuer, as an operator does, and serves it at its
    /// address. Every document listed is at one origin.
    pub async fn list_document(&mut self, address: &str, document: &Value) {
        let url = Url::parse(address).unwrap();
        let origin = url.origin().ascii_serialization();
        let served = self.issuer.documents.address.clone();
        let from = &self.issuer.settings.documents_from;
        assert!(
            from.as_ref().is_none_or(|from| from.origin == origin),
            "the documents are all at one origin, not also at {origin}",
        );
        self.issuer
            .documents
            .serve(url.path(), Served::document(document));
        self.issuer
            .configure(|settings| {
                settings.documents_from = Some(StandIn { origin, served });
                settings.clients.documents.push(address.to_owned());
            })
            .await;
    }

    /// A page's client document, as `issuer::documents` writes one, listed at the issuer.
    pub async fn list_page_document(&mut self, address: &str, redirect: &str) {
        let mut listed = document("/", &[redirect]);
        listed["client_id"] = json!(address);
        listed["client_name"] = json!("A page of the tests");
        self.list_document(address, &listed).await;
    }

    /// Lets a page at `origin` call the issuer and the brokers, as the construct's
    /// `pageOrigins` of each does.
    pub async fn page_origin(&mut self, origin: &str) {
        for broker in &self.brokers {
            broker.state().page_origins.push(origin.to_owned());
        }
        let origin = origin.to_owned();
        self.issuer
            .configure(|settings| settings.page_origins.push(origin))
            .await;
    }

    /// The broker at `address`.
    pub fn at(&self, address: &str) -> &Broker {
        let found = self.brokers.iter().find(|it| it.address == address);
        found.unwrap_or_else(|| panic!("no broker at {address}"))
    }

    /// How many times the site of client documents was asked for the one at `address`.
    pub fn fetched(&self, address: &str) -> usize {
        let path = Url::parse(address).unwrap().path().to_owned();
        let asked = self.issuer.documents.asked();
        asked.iter().filter(|asked| **asked == path).count()
    }

    /// Takes `person` off the team of id `team` at GitHub.
    pub fn take_off(&self, team: u64, person: u64) {
        let mut world = self.issuer.github().world();
        let found = world.teams.iter_mut().find(|found| found.id == team);
        found.expect("the team").members.remove(&person);
    }

    /// Puts `person` on the team of id `team` at GitHub.
    pub fn put_on(&self, team: u64, person: u64) {
        put_on(&self.issuer, team, person);
    }

    /// A person's browser, signed in at GitHub already as `person`.
    pub fn browser(&self, person: u64) -> Browser {
        Browser {
            github: self.issuer.github().address.clone(),
            person,
        }
    }
}

fn put_on(issuer: &Running, team: u64, person: u64) {
    let mut world = issuer.github().world();
    world.join(ORGANIZATION, person);
    let found = world.teams.iter_mut().find(|found| found.id == team);
    found.expect("the team").members.insert(person);
}

/// What a broker's stand-in for API Gateway made of a call.
#[derive(Clone, Debug)]
pub struct Call {
    pub path: String,
    /// The token's claims where the check took it, or why it refused it.
    pub taken: Result<Value, String>,
}

/// What a broker knows, and what a test changes about it.
pub struct Gateway {
    /// The issuer it takes the tokens of, as they name it.
    pub issuer: String,
    /// Its addresses: the `aud` it takes.
    pub addresses: Vec<String>,
    /// The origins whose pages may call it.
    pub page_origins: Vec<String>,
    /// The tunnels it lists for each owner, by the token's `sub`.
    pub tunnels: HashMap<String, Vec<Value>>,
    /// Each call that came with a token, in order.
    pub calls: Vec<Call>,
}

/// A broker of this release at an issuer outside its deployment, with API Gateway's JWT
/// authorizer in front of it: it serves RFC 9728's document at the standard path and
/// nothing at the old one, and lists the tunnels of whoever the token names.
pub struct Broker {
    pub address: String,
    state: Arc<Mutex<Gateway>>,
}

impl Broker {
    pub async fn start(issuer: &str) -> Broker {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(Mutex::new(Gateway {
            issuer: issuer.to_owned(),
            addresses: vec![address.clone()],
            page_origins: Vec::new(),
            tunnels: HashMap::new(),
            calls: Vec::new(),
        }));
        let router = Router::new()
            .fallback(answer)
            .with_state(Arc::clone(&state));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Broker { address, state }
    }

    pub fn state(&self) -> MutexGuard<'_, Gateway> {
        self.state.lock().unwrap()
    }

    /// Gives the owner of `subject` a tunnel named `name`, which a device has registered.
    pub fn tunnel(&self, subject: &str, name: &str) {
        let tunnel =
            json!({"id": format!("id-of-{name}"), "name": name, "online": true, "services": []});
        let mut state = self.state();
        state
            .tunnels
            .entry(subject.to_owned())
            .or_default()
            .push(tunnel);
    }

    /// Each call that came with a token, in order.
    pub fn calls(&self) -> Vec<Call> {
        self.state().calls.clone()
    }
}

fn json_answer(
    status: StatusCode,
    body: &Value,
    cors: &[(header::HeaderName, String)],
) -> Response {
    let kind = [(header::CONTENT_TYPE, "application/json")];
    let mut answer = (status, kind, body.to_string()).into_response();
    for (name, value) in cors {
        answer
            .headers_mut()
            .insert(name.clone(), value.parse().unwrap());
    }
    answer
}

async fn answer(
    State(state): State<Arc<Mutex<Gateway>>>,
    method: Method,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> Response {
    let (issuer, addresses, listed) = {
        let state = state.lock().unwrap();
        let origin = headers.get(header::ORIGIN).and_then(|it| it.to_str().ok());
        let listed = origin.filter(|origin| state.page_origins.iter().any(|it| it == origin));
        let listed = listed.map(str::to_owned);
        (state.issuer.clone(), state.addresses.clone(), listed)
    };
    // As API Gateway answers a page of a listed origin, and no other.
    let mut cors = Vec::new();
    if let Some(origin) = &listed {
        cors.push((header::ACCESS_CONTROL_ALLOW_ORIGIN, origin.clone()));
        cors.push((header::VARY, "origin".to_owned()));
    }
    if method == Method::OPTIONS {
        if listed.is_some() {
            let methods = "GET,POST,DELETE".to_owned();
            let asked = "authorization,content-type,mcp-protocol-version".to_owned();
            cors.push((header::ACCESS_CONTROL_ALLOW_METHODS, methods));
            cors.push((header::ACCESS_CONTROL_ALLOW_HEADERS, asked));
        }
        return json_answer(StatusCode::NO_CONTENT, &json!({}), &cors);
    }
    let path = uri.path().to_owned();
    match (&method, path.as_str()) {
        (&Method::GET, "/.well-known/oauth-protected-resource") => {
            let document = json!({
                "resource": addresses[0],
                "authorization_servers": [issuer],
                "scopes_supported": ["tunnels"],
                "bearer_methods_supported": ["header"],
                "zae_tunnel": {"build": "the-build", "addresses": addresses},
            });
            return json_answer(StatusCode::OK, &document, &cors);
        }
        // A broker at an issuer outside its deployment serves nothing at the old path
        // (spec #360, decision 38).
        (&Method::GET, "/.well-known/zae-tunnel") => {
            let missing = json!({"message": "Not Found"});
            return json_answer(StatusCode::NOT_FOUND, &missing, &cors);
        }
        _ => {}
    }
    let token = headers.get(header::AUTHORIZATION);
    let token = token.and_then(|it| it.to_str().ok()?.strip_prefix("Bearer "));
    let token = token.unwrap_or_default().to_owned();
    let taken = checked(&issuer, &addresses, &token).await;
    let mut state = state.lock().unwrap();
    let call = Call {
        path: path.clone(),
        taken: taken.clone(),
    };
    state.calls.push(call);
    let Ok(claims) = taken else {
        let refused = json!({"message": "Unauthorized"});
        return json_answer(StatusCode::UNAUTHORIZED, &refused, &cors);
    };
    match (method, path.as_str()) {
        (Method::GET, "/tunnels") => {
            let owner = claims["sub"].as_str().unwrap_or_default();
            let tunnels = state.tunnels.get(owner).cloned().unwrap_or_default();
            json_answer(StatusCode::OK, &json!({"tunnels": tunnels}), &cors)
        }
        _ => {
            let missing = json!({"error": "not_found", "message": "no such call"});
            json_answer(StatusCode::NOT_FOUND, &missing, &cors)
        }
    }
}

/// The token's claims, where API Gateway's JWT authorizer, as the construct configures it,
/// takes it for a broker at `addresses` of `issuer`: or why it does not.
async fn checked(issuer: &str, addresses: &[String], token: &str) -> Result<Value, String> {
    let http = reqwest::Client::new();
    let get = async |url: &str| -> Result<Value, String> {
        let answer = http.get(url).send().await.map_err(|e| e.to_string())?;
        answer.json::<Value>().await.map_err(|e| e.to_string())
    };
    // The authorizer reads OpenID Connect's configuration of the issuer, and its keys.
    let configuration = get(&format!("{issuer}/.well-known/openid-configuration")).await?;
    let keys = configuration["jwks_uri"].as_str().ok_or("no jwks_uri")?;
    let keys = get(keys).await?;
    let header = jsonwebtoken::decode_header(token).map_err(|e| e.to_string())?;
    let keys = keys["keys"].as_array().ok_or("no keys")?;
    let key = keys
        .iter()
        .find(|key| key["kid"].as_str() == header.kid.as_deref());
    let key = key.ok_or("no key of the issuer's signed it")?;
    let n = key["n"].as_str().ok_or("no n")?;
    let e = key["e"].as_str().ok_or("no e")?;
    let key = jsonwebtoken::DecodingKey::from_rsa_components(n, e).map_err(|e| e.to_string())?;
    let mut validation = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::RS256);
    validation.set_audience(addresses);
    validation.set_issuer(&[issuer]);
    validation.set_required_spec_claims(&["exp", "iss", "aud"]);
    let claims = jsonwebtoken::decode::<Value>(token, &key, &validation);
    let claims = claims.map_err(|e| e.to_string())?.claims;
    let scopes = claims["scope"].as_str().unwrap_or_default();
    if !scopes.split(' ').any(|scope| scope == "tunnels") {
        return Err(format!("the scope is {scopes:?}, not tunnels"));
    }
    Ok(claims)
}

/// A person's browser, signed in at GitHub already.
pub struct Browser {
    github: String,
    pub person: u64,
}

/// Where a browser was left: the address of the last page, its status and its text.
#[derive(Debug)]
pub struct Left {
    pub at: Url,
    pub status: u16,
    pub text: String,
}

impl Browser {
    /// Goes to `address`, follows each address it is sent to, and brings each origin's
    /// cookies back to it, to the page it is left at: as a browser follows a sign-in from
    /// the issuer to GitHub and back, to the client.
    pub async fn go(&self, address: &str) -> Left {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let github = Url::parse(&self.github).unwrap().origin();
        let session = format!("{}={}", issuer::github::SESSION, self.person);
        let mut jar: HashMap<String, Vec<String>> = HashMap::new();
        jar.insert(github.ascii_serialization(), vec![session]);
        let mut at = Url::parse(address).unwrap();
        for _ in 0..8 {
            let origin = at.origin().ascii_serialization();
            let mut request = http.get(at.clone());
            if let Some(cookies) = jar.get(&origin) {
                request = request.header(header::COOKIE, cookies.join("; "));
            }
            let answer = request.send().await.unwrap();
            for set in answer.headers().get_all(header::SET_COOKIE) {
                let set = set.to_str().unwrap();
                let cookie = set.split(';').next().unwrap().to_owned();
                jar.entry(origin.clone()).or_default().push(cookie);
            }
            let status = answer.status();
            match answer.headers().get(header::LOCATION) {
                Some(location) if status.is_redirection() => {
                    at = at.join(location.to_str().unwrap()).unwrap();
                }
                _ => {
                    let text = answer.text().await.unwrap();
                    let status = status.as_u16();
                    return Left { at, status, text };
                }
            }
        }
        panic!("the browser was sent on too long: {at}");
    }
}
