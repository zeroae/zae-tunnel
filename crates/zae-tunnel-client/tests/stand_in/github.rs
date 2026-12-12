//! A stand-in for GitHub, in this process on loopback: the page where a person signs in,
//! and the routes an issuer of ours calls as its GitHub App. It answers as GitHub does,
//! refuses, or does not answer at all, as a test sets it (spec #360, "One new seam: the
//! GitHub fixture"). It lives beside the stand-in for a deployment, where the joined tests
//! find it, and a test program takes it in with `#[path]`.
//!
//! What it gives out (a code, a person's token, an installation's token) it keeps a list
//! of, so that a test can look for each where none should be.

// Each test program uses a part of it.
#![allow(dead_code)]

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, MutexGuard},
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    Router,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use serde_json::{Value, json};
use url::{Url, form_urlencoded};

/// The cookie that says who is signed in to GitHub in a browser. Its value is the
/// person's id.
pub const SESSION: &str = "github_session";

/// The GitHub App, as GitHub has it from the App's registration.
pub struct App {
    pub id: String,
    pub client_id: String,
    pub client_secret: String,
    pub installation: String,
    /// The App's one callback: where GitHub sends a person back.
    pub callback: String,
    /// The public half of the App's private key.
    pub key: DecodingKey,
}

/// How the routes the issuer calls answer: the code exchange, `/user`, the installation's
/// token and a team's membership. The page where a person signs in is a browser's, and
/// answers whatever this is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answering {
    /// As GitHub does.
    AsGitHub,
    /// GitHub answers and refuses: it takes no code, and every call of the API is `401`,
    /// as for an App whose installation is gone.
    Refusing,
    /// `503`, as in an outage.
    Unavailable,
    /// `403` with no requests left, as GitHub answers past the installation's rate limit.
    RateLimited,
    /// `403` with `retry-after`, as GitHub answers past a secondary rate limit.
    SlowedDown,
    /// Nothing: the connection is taken and no answer ever comes.
    Silent,
}

pub struct Organization {
    pub login: String,
    pub id: u64,
    /// Its members' ids.
    pub members: HashSet<u64>,
}

pub struct Team {
    /// Its organisation's login.
    pub organization: String,
    pub id: u64,
    pub slug: String,
    /// Its members' ids.
    pub members: HashSet<u64>,
}

/// GitHub as a test sets it.
pub struct World {
    pub answering: Answering,
    /// Each person's login, by their id.
    pub people: HashMap<u64, String>,
    pub organizations: Vec<Organization>,
    pub teams: Vec<Team>,
    /// What each route was asked, in order: its method and path.
    pub asked: Vec<String>,
    /// Every code and token given out.
    pub given: Vec<String>,
    /// Codes not yet exchanged, with the person each is for.
    codes: HashMap<String, u64>,
    /// Each person's token, with the person it is for.
    tokens: HashMap<String, u64>,
    installation_tokens: HashSet<String>,
    /// The App as GitHub has it, which a test may change under the issuer.
    pub app: App,
}

impl World {
    fn give(&mut self, prefix: &str) -> String {
        let given = format!("{prefix}_fixture_{}", self.given.len() + 1);
        self.given.push(given.clone());
        given
    }

    /// Takes someone into an organisation.
    pub fn join(&mut self, organization: &str, person: u64) {
        let found = self.organizations.iter_mut();
        let mut found = found.filter(|found| found.login == organization);
        found.next().unwrap().members.insert(person);
    }
}

#[derive(Clone)]
pub struct GitHub {
    pub address: String,
    world: Arc<Mutex<World>>,
}

impl GitHub {
    /// GitHub, with the App registered and installed, and nobody in it yet.
    pub async fn start(app: App) -> GitHub {
        let world = Arc::new(Mutex::new(World {
            answering: Answering::AsGitHub,
            people: HashMap::new(),
            organizations: Vec::new(),
            teams: Vec::new(),
            asked: Vec::new(),
            given: Vec::new(),
            codes: HashMap::new(),
            tokens: HashMap::new(),
            installation_tokens: HashSet::new(),
            app,
        }));
        let router = Router::new()
            .route("/login/oauth/authorize", get(sign_in))
            .route("/login/oauth/access_token", post(exchange))
            .route("/user", get(user))
            .route("/user/{id}", get(user_by_id))
            .route(
                "/app/installations/{installation}/access_tokens",
                post(installation),
            )
            .route("/orgs/{organization}", get(organization))
            .route("/orgs/{organization}/teams/{team}", get(team))
            .route(
                "/organizations/{organization}/memberships/{login}",
                get(organization_membership),
            )
            .route("/organizations/{organization}/team/{team}", get(team_by_id))
            .route(
                "/organizations/{organization}/team/{team}/memberships/{login}",
                get(membership_by_id),
            )
            .with_state(Arc::clone(&world));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        GitHub { address, world }
    }

    /// What GitHub holds, to read or change.
    pub fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap()
    }

    pub fn answering(&self, answering: Answering) {
        self.world().answering = answering;
    }

    pub fn person(&self, id: u64, login: &str) {
        self.world().people.insert(id, login.to_owned());
    }

    pub fn organization(&self, login: &str, id: u64) {
        let members = HashSet::new();
        let login = login.to_owned();
        let organization = Organization { login, id, members };
        self.world().organizations.push(organization);
    }

    /// Gives the team `id` another name, as its organisation's owner can.
    pub fn rename_team(&self, id: u64, slug: &str) {
        let mut world = self.world();
        let team = world.teams.iter_mut().find(|team| team.id == id);
        team.unwrap().slug = slug.to_owned();
    }

    /// Ends every installation token given so far before its hour is up, as GitHub does
    /// when an App is suspended and restored or its permissions change.
    pub fn end_installation_tokens(&self) {
        self.world().installation_tokens.clear();
    }

    /// Deletes the team `id`, as its organisation's owner can.
    pub fn delete_team(&self, id: u64) {
        self.world().teams.retain(|team| team.id != id);
    }

    /// A team of an organisation, with these members, who are the organisation's too.
    pub fn team(&self, organization: &str, id: u64, slug: &str, members: &[u64]) {
        let mut world = self.world();
        for member in members {
            world.join(organization, *member);
        }
        world.teams.push(Team {
            organization: organization.to_owned(),
            id,
            slug: slug.to_owned(),
            members: members.iter().copied().collect(),
        });
    }
}

fn not_found() -> Response {
    let message = json!({"message": "Not Found"});
    (StatusCode::NOT_FOUND, message.to_string()).into_response()
}

fn json_answer(status: StatusCode, body: Value) -> Response {
    let kind = [(header::CONTENT_TYPE, "application/json; charset=utf-8")];
    (status, kind, body.to_string()).into_response()
}

fn bearer(headers: &HeaderMap) -> String {
    let value = headers.get(header::AUTHORIZATION);
    let value = value
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    value.strip_prefix("Bearer ").unwrap_or_default().to_owned()
}

fn query(uri: &Uri) -> HashMap<String, String> {
    let query = uri.query().unwrap_or_default().as_bytes();
    form_urlencoded::parse(query).into_owned().collect()
}

/// How a route the issuer calls answers when GitHub is not answering as itself, or `None`
/// when it is.
async fn unless_answering(world: &Arc<Mutex<World>>, asked: String) -> Option<Response> {
    let answering = {
        let mut world = world.lock().unwrap();
        world.asked.push(asked);
        world.answering
    };
    match answering {
        Answering::AsGitHub => None,
        Answering::Refusing => None,
        Answering::Unavailable => Some(StatusCode::SERVICE_UNAVAILABLE.into_response()),
        Answering::RateLimited => {
            let message = json!({"message": "API rate limit exceeded for installation."});
            let mut answer = json_answer(StatusCode::FORBIDDEN, message);
            let none_left = HeaderValue::from_static("0");
            answer
                .headers_mut()
                .insert("x-ratelimit-remaining", none_left);
            Some(answer)
        }
        Answering::SlowedDown => {
            let message = json!({"message": "You have exceeded a secondary rate limit."});
            let mut answer = json_answer(StatusCode::FORBIDDEN, message);
            let later = HeaderValue::from_static("60");
            answer.headers_mut().insert(header::RETRY_AFTER, later);
            Some(answer)
        }
        Answering::Silent => std::future::pending().await,
    }
}

fn refusing(world: &Arc<Mutex<World>>) -> bool {
    world.lock().unwrap().answering == Answering::Refusing
}

fn bad_credentials() -> Response {
    let message = json!({"message": "Bad credentials"});
    json_answer(StatusCode::UNAUTHORIZED, message)
}

/// GitHub's page where a person authorises the App. A person signed in already is sent
/// straight back with a code, as GitHub does once they have authorised the App before.
async fn sign_in(State(world): State<Arc<Mutex<World>>>, uri: Uri, headers: HeaderMap) -> Response {
    let asked = query(&uri);
    let mut world = world.lock().unwrap();
    world.asked.push("GET /login/oauth/authorize".to_owned());
    let ours = asked.get("client_id") == Some(&world.app.client_id);
    let callback = asked.get("redirect_uri") == Some(&world.app.callback);
    if !ours || !callback {
        // GitHub shows the person an error and sends them nowhere.
        let why = "The redirect_uri is not associated with this application.";
        return (StatusCode::BAD_REQUEST, why).into_response();
    }
    let cookies = headers.get_all(header::COOKIE).iter();
    let cookies = cookies.filter_map(|cookie| cookie.to_str().ok());
    let session = cookies
        .flat_map(|cookie| cookie.split(';'))
        .find_map(|cookie| {
            let (name, value) = cookie.trim().split_once('=')?;
            (name == SESSION).then(|| value.parse::<u64>().ok())?
        });
    let Some(person) = session.filter(|person| world.people.contains_key(person)) else {
        return (StatusCode::OK, "Sign in to GitHub").into_response();
    };
    let code = world.give("code");
    world.codes.insert(code.clone(), person);
    let mut back = Url::parse(&world.app.callback).unwrap();
    back.query_pairs_mut().append_pair("code", &code);
    if let Some(state) = asked.get("state") {
        back.query_pairs_mut().append_pair("state", state);
    }
    (StatusCode::FOUND, [(header::LOCATION, back.to_string())]).into_response()
}

/// Where the App exchanges a person's code for a token of the person's.
async fn exchange(State(world): State<Arc<Mutex<World>>>, body: String) -> Response {
    let asked = "POST /login/oauth/access_token".to_owned();
    if let Some(answer) = unless_answering(&world, asked).await {
        return answer;
    }
    let form: HashMap<String, String> = form_urlencoded::parse(body.as_bytes())
        .into_owned()
        .collect();
    let mut world = world.lock().unwrap();
    let app = &world.app;
    let ours = form.get("client_id") == Some(&app.client_id)
        && form.get("client_secret") == Some(&app.client_secret)
        && form.get("redirect_uri") == Some(&app.callback);
    let code = form.get("code").and_then(|code| world.codes.remove(code));
    match code {
        Some(person) if ours && world.answering == Answering::AsGitHub => {
            let token = world.give("ghu");
            world.tokens.insert(token.clone(), person);
            let answer = json!({"access_token": token, "token_type": "bearer", "scope": ""});
            json_answer(StatusCode::OK, answer)
        }
        // GitHub answers 200, with an error, for a code it does not take.
        _ => json_answer(
            StatusCode::OK,
            json!({
                "error": "bad_verification_code",
                "error_description": "The code passed is incorrect or expired.",
            }),
        ),
    }
}

/// Who a person's token is for.
async fn user(State(world): State<Arc<Mutex<World>>>, headers: HeaderMap) -> Response {
    if let Some(answer) = unless_answering(&world, "GET /user".to_owned()).await {
        return answer;
    }
    if refusing(&world) {
        return bad_credentials();
    }
    let world = world.lock().unwrap();
    let person = world.tokens.get(&bearer(&headers));
    match person.and_then(|id| Some((id, world.people.get(id)?))) {
        Some((id, login)) => json_answer(StatusCode::OK, json!({"id": id, "login": login})),
        None => bad_credentials(),
    }
}

/// A person by their id, whose login may have changed since: asked as the App's
/// installation.
async fn user_by_id(
    State(world): State<Arc<Mutex<World>>>,
    Path(id): Path<u64>,
    headers: HeaderMap,
) -> Response {
    if let Some(answer) = unless_answering(&world, format!("GET /user/{id}")).await {
        return answer;
    }
    if refusing(&world) {
        return bad_credentials();
    }
    let world = world.lock().unwrap();
    if !world.installation_tokens.contains(&bearer(&headers)) {
        return bad_credentials();
    }
    match world.people.get(&id) {
        Some(login) => json_answer(StatusCode::OK, json!({"id": id, "login": login})),
        None => not_found(),
    }
}

/// An installation's token, for a JWT the App signed with its private key.
async fn installation(
    State(world): State<Arc<Mutex<World>>>,
    Path(installation): Path<String>,
    headers: HeaderMap,
) -> Response {
    let asked = format!("POST /app/installations/{installation}/access_tokens");
    if let Some(answer) = unless_answering(&world, asked).await {
        return answer;
    }
    if refusing(&world) {
        return bad_credentials();
    }
    let mut world = world.lock().unwrap();
    let mut validation = Validation::new(Algorithm::RS256);
    validation.set_issuer(&[&world.app.id]);
    validation.set_required_spec_claims(&["exp", "iat", "iss"]);
    let proof = jsonwebtoken::decode::<Value>(&bearer(&headers), &world.app.key, &validation);
    // GitHub takes a JWT that lasts ten minutes at most.
    let lasts = proof.as_ref().ok().and_then(|proof| {
        let claims = &proof.claims;
        claims["exp"].as_u64()?.checked_sub(claims["iat"].as_u64()?)
    });
    if lasts.is_none_or(|lasts| lasts > 600) {
        let message = json!({"message": "A JSON web token could not be decoded"});
        return json_answer(StatusCode::UNAUTHORIZED, message);
    }
    if installation != world.app.installation {
        return not_found();
    }
    let token = world.give("ghs");
    world.installation_tokens.insert(token.clone());
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let expires = now.as_secs() + 3600;
    json_answer(
        StatusCode::CREATED,
        json!({"token": token, "expires_at": expires}),
    )
}

/// The answer to a call the App makes as its installation, before the world is read:
/// GitHub's answer where it is not answering as itself, or refuses the token.
async fn as_installation(
    world: &Arc<Mutex<World>>,
    asked: String,
    headers: &HeaderMap,
) -> Option<Response> {
    if let Some(answer) = unless_answering(world, asked).await {
        return Some(answer);
    }
    if refusing(world) {
        return Some(bad_credentials());
    }
    let world = world.lock().unwrap();
    let ours = world.installation_tokens.contains(&bearer(headers));
    (!ours).then(bad_credentials)
}

fn team_json(world: &World, team: &Team) -> Value {
    let organization = world
        .organizations
        .iter()
        .find(|found| found.login.eq_ignore_ascii_case(&team.organization));
    let organization = organization.expect("a team's organisation");
    json!({
        "id": team.id,
        "slug": team.slug,
        "name": team.slug,
        "organization": {"login": organization.login, "id": organization.id},
    })
}

/// An organisation by its login, as GitHub has it now.
async fn organization(
    State(world): State<Arc<Mutex<World>>>,
    Path(login): Path<String>,
    headers: HeaderMap,
) -> Response {
    let asked = format!("GET /orgs/{login}");
    if let Some(answer) = as_installation(&world, asked, &headers).await {
        return answer;
    }
    let world = world.lock().unwrap();
    let found = world.organizations.iter();
    let mut found = found.filter(|found| found.login.eq_ignore_ascii_case(&login));
    match found.next() {
        Some(found) => json_answer(
            StatusCode::OK,
            json!({"login": found.login, "id": found.id}),
        ),
        None => not_found(),
    }
}

/// A team by its organisation's login and its name, as GitHub has them now.
async fn team(
    State(world): State<Arc<Mutex<World>>>,
    Path((organization, slug)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let asked = format!("GET /orgs/{organization}/teams/{slug}");
    if let Some(answer) = as_installation(&world, asked, &headers).await {
        return answer;
    }
    let world = world.lock().unwrap();
    let found = world
        .teams
        .iter()
        .find(|team| team.organization.eq_ignore_ascii_case(&organization) && team.slug == slug);
    match found {
        Some(team) => json_answer(StatusCode::OK, team_json(&world, team)),
        None => not_found(),
    }
}

/// The team of an organisation, both by GitHub's ids, which never change.
fn by_id(world: &World, organization: u64, team: u64) -> Option<&Team> {
    let login = &world
        .organizations
        .iter()
        .find(|found| found.id == organization)?
        .login;
    let mut teams = world.teams.iter();
    teams.find(|found| found.id == team && found.organization.eq_ignore_ascii_case(login))
}

/// A team by its organisation's id and its own.
async fn team_by_id(
    State(world): State<Arc<Mutex<World>>>,
    Path((organization, id)): Path<(u64, u64)>,
    headers: HeaderMap,
) -> Response {
    let asked = format!("GET /organizations/{organization}/team/{id}");
    if let Some(answer) = as_installation(&world, asked, &headers).await {
        return answer;
    }
    let world = world.lock().unwrap();
    match by_id(&world, organization, id) {
        Some(team) => json_answer(StatusCode::OK, team_json(&world, team)),
        None => not_found(),
    }
}

/// Whether a person is a member of a team, the team by its organisation's id and its own.
async fn membership_by_id(
    State(world): State<Arc<Mutex<World>>>,
    Path((organization, id, login)): Path<(u64, u64, String)>,
    headers: HeaderMap,
) -> Response {
    let asked = format!("GET /organizations/{organization}/team/{id}/memberships/{login}");
    if let Some(answer) = as_installation(&world, asked, &headers).await {
        return answer;
    }
    let world = world.lock().unwrap();
    let person = world.people.iter().find(|(_, name)| **name == login);
    match (person, by_id(&world, organization, id)) {
        (Some((person, _)), Some(team)) if team.members.contains(person) => {
            json_answer(StatusCode::OK, json!({"state": "active", "role": "member"}))
        }
        _ => not_found(),
    }
}

/// Whether a person is a member of an organisation, by its id.
async fn organization_membership(
    State(world): State<Arc<Mutex<World>>>,
    Path((organization, login)): Path<(u64, String)>,
    headers: HeaderMap,
) -> Response {
    let asked = format!("GET /organizations/{organization}/memberships/{login}");
    if let Some(answer) = as_installation(&world, asked, &headers).await {
        return answer;
    }
    let world = world.lock().unwrap();
    let person = world.people.iter().find(|(_, name)| **name == login);
    let found = world
        .organizations
        .iter()
        .find(|found| found.id == organization);
    match (person, found) {
        (Some((person, _)), Some(found)) if found.members.contains(person) => {
            json_answer(StatusCode::OK, json!({"state": "active", "role": "member"}))
        }
        _ => not_found(),
    }
}
