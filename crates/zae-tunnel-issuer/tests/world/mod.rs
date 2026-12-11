//! PROTOTYPE (issue #352). What the issuer's tests run against, all on loopback:
//! AWS's emulator for DynamoDB and KMS, and one server that stands in for GitHub and
//! for the host of the clients' documents. Nothing here can reach AWS or GitHub.

// Each test program uses a part of it.
#![allow(dead_code)]

use std::{
    collections::{HashMap, HashSet},
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
};

use aws_credential_types::{Credentials, provider::SharedCredentialsProvider};
use aws_sdk_dynamodb::types::{
    AttributeDefinition, BillingMode, GlobalSecondaryIndex, KeySchemaElement, KeyType, Projection,
    ProjectionType, ScalarAttributeType,
};
use aws_sdk_kms::types::{KeySpec, KeyUsageType};
use aws_smithy_http_client::{
    Builder,
    tls::{self, TlsContext, TrustStore, rustls_provider::CryptoMode},
};
use aws_smithy_runtime_api::client::behavior_version::BehaviorVersion;
use aws_types::{SdkConfig, region::Region};
use axum::{
    Json, Router,
    extract::{Path as Segment, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use rsa::{pkcs8::DecodePublicKey, traits::PublicKeyParts};
use serde_json::{Value, json};
use tempfile::TempDir;
use zae_tunnel_issuer::store::FAMILIES;

const INSTALLER: &str = include_str!("../../../../scripts/install-aws-emulator.sh");

/// A running emulator. Dropped, it is gone, with all it holds.
pub struct Emulator {
    program: Child,
    pub config: SdkConfig,
    _home: TempDir,
}

impl Drop for Emulator {
    fn drop(&mut self) {
        let _ = self.program.kill();
        let _ = self.program.wait();
    }
}

fn program() -> PathBuf {
    let version = INSTALLER.lines().find_map(|l| l.strip_prefix("VERSION="));
    let cache = match std::env::var_os("XDG_CACHE_HOME").filter(|folder| !folder.is_empty()) {
        Some(folder) => PathBuf::from(folder),
        None => Path::new(&std::env::var_os("HOME").expect("HOME is not set")).join(".cache"),
    };
    let installed = format!("zae-tunnel/aws-emulator-{}", version.unwrap());
    let program = cache
        .join(installed)
        .join("opt/aws-emulator/bin/aws-emulator");
    assert!(
        program.exists(),
        "these tests need AWS's emulator: run scripts/install-aws-emulator.sh",
    );
    program
}

impl Emulator {
    pub fn start() -> Emulator {
        let home = tempfile::tempdir().unwrap();
        let mut program = Command::new(program())
            .args(["--port", "0", "--telemetry", "off", "--auth", "off"])
            .args(["--idle-timeout", "300"])
            .env_clear()
            .env("HOME", home.path())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(program.stdout.take().unwrap()).lines();
        let started = lines.find_map(|line| {
            let line: Value = serde_json::from_str(&line.unwrap()).ok()?;
            let field = |name: &str| line["fields"][name].as_str().map(str::to_owned);
            Some((field("endpoint_url")?, field("ca_file")?))
        });
        let (url, authority) = started.expect("the emulator does not start");
        std::thread::spawn(move || lines.for_each(drop));
        let trust = TrustStore::empty().with_pem_certificate(std::fs::read(authority).unwrap());
        let tls = TlsContext::builder().with_trust_store(trust).build();
        let http = Builder::new()
            .tls_provider(tls::Provider::Rustls(CryptoMode::Ring))
            .tls_context(tls.unwrap())
            .build_https();
        let credentials = Credentials::new("test", "test", None, None, "made up");
        let config = SdkConfig::builder()
            .behavior_version(BehaviorVersion::v2026_11_17())
            .endpoint_url(&url)
            .region(Region::from_static("us-east-1"))
            .credentials_provider(SharedCredentialsProvider::new(credentials))
            .http_client(http)
            .build();
        Emulator {
            program,
            config,
            _home: home,
        }
    }

    /// The issuer's table, as the proof's stack makes it.
    pub async fn table(&self, name: &str) -> aws_sdk_dynamodb::Client {
        let dynamodb = aws_sdk_dynamodb::Client::new(&self.config);
        let attribute = |name: &str| {
            AttributeDefinition::builder()
                .attribute_name(name)
                .attribute_type(ScalarAttributeType::S)
                .build()
                .unwrap()
        };
        let key = |name: &str| {
            KeySchemaElement::builder()
                .attribute_name(name)
                .key_type(KeyType::Hash)
                .build()
                .unwrap()
        };
        let keys_only = Projection::builder().projection_type(ProjectionType::KeysOnly);
        let families = GlobalSecondaryIndex::builder()
            .index_name(FAMILIES)
            .key_schema(key("family"))
            .projection(keys_only.build())
            .build()
            .unwrap();
        dynamodb
            .create_table()
            .table_name(name)
            .billing_mode(BillingMode::PayPerRequest)
            .attribute_definitions(attribute("pk"))
            .attribute_definitions(attribute("family"))
            .key_schema(key("pk"))
            .global_secondary_indexes(families)
            .send()
            .await
            .unwrap();
        // The emulator makes a table in its own time.
        loop {
            let table = dynamodb.describe_table().table_name(name).send().await;
            let status = table.ok().and_then(|table| table.table?.table_status);
            if status == Some(aws_sdk_dynamodb::types::TableStatus::Active) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        dynamodb
    }

    /// An RSA key that signs, and its public half as GitHub would hold it.
    pub async fn key(&self) -> (String, DecodingKey) {
        let kms = aws_sdk_kms::Client::new(&self.config);
        let made = kms
            .create_key()
            .key_spec(KeySpec::Rsa2048)
            .key_usage(KeyUsageType::SignVerify)
            .send()
            .await
            .unwrap();
        let id = made.key_metadata.unwrap().key_id;
        let public = kms.get_public_key().key_id(&id).send().await.unwrap();
        let der = public.public_key.unwrap().into_inner();
        // KMS gives a SubjectPublicKeyInfo.
        let key = rsa::PublicKey::from_public_key_der(&der).unwrap();
        let n = key.n().to_be_bytes_trimmed_vartime();
        let e = key.e().to_be_bytes_trimmed_vartime();
        (id, DecodingKey::from_rsa_raw_components(&n, &e))
    }
}

/// The App's id at the stand-in.
pub const APP: &str = "424242";
pub const INSTALLATION: &str = "7";
pub const CLIENT_ID: &str = "Iv1.standin";
pub const CLIENT_SECRET: &str = "stand-in-secret";

/// A team as GitHub holds it.
pub struct Team {
    pub slug: String,
    pub members: HashSet<u64>,
}

/// GitHub and the host of the clients' documents, as the tests set them.
pub struct World {
    pub organization: (String, u64),
    /// Each person's login, by their id.
    pub people: HashMap<u64, String>,
    pub teams: HashMap<u64, Team>,
    /// GitHub answers 503 to everything.
    pub down: bool,
    /// Who is signed in to GitHub in the browser.
    pub at_browser: u64,
    /// The App's public key, which GitHub has from the App's registration.
    pub app: DecodingKey,
    /// How many proofs of the App's GitHub took.
    pub proofs: u32,
    /// Each document by its path: status, content type and body.
    pub documents: HashMap<String, (u16, String, String)>,
    /// How many times each document was fetched.
    pub fetched: HashMap<String, u32>,
}

pub type Shared = Arc<Mutex<World>>;

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, Json(json!({"message": "Not Found"}))).into_response()
}

fn bearer(headers: &HeaderMap) -> String {
    let value = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    value
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default()
        .to_owned()
}

/// Refuses whatever is not asked as the installation, as GitHub does.
macro_rules! installed {
    ($world:expr, $headers:expr) => {
        if $world.down {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        if bearer(&$headers) != "installation-token" {
            return StatusCode::UNAUTHORIZED.into_response();
        }
    };
}

/// GitHub's sign-in page, for a browser that is signed in already: straight back.
async fn sign_in(
    State(world): State<Shared>,
    axum::extract::Query(asked): axum::extract::Query<HashMap<String, String>>,
) -> Response {
    let world = world.lock().unwrap();
    let mut back = url::Url::parse(&asked["redirect_uri"]).unwrap();
    back.query_pairs_mut()
        .append_pair("code", &format!("code-{}", world.at_browser))
        .append_pair("state", &asked["state"]);
    (StatusCode::FOUND, [(header::LOCATION, back.to_string())]).into_response()
}

async fn exchange(State(world): State<Shared>, body: String) -> Response {
    let world = world.lock().unwrap();
    if world.down {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let form: HashMap<String, String> = url::form_urlencoded::parse(body.as_bytes())
        .into_owned()
        .collect();
    let ours = form.get("client_id").map(String::as_str) == Some(CLIENT_ID)
        && form.get("client_secret").map(String::as_str) == Some(CLIENT_SECRET);
    match form.get("code").and_then(|code| code.strip_prefix("code-")) {
        Some(id) if ours => Json(json!({"access_token": format!("user-{id}")})).into_response(),
        _ => Json(json!({"error": "bad_verification_code"})).into_response(),
    }
}

async fn user(State(world): State<Shared>, headers: HeaderMap) -> Response {
    let world = world.lock().unwrap();
    if world.down {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let id = bearer(&headers)
        .strip_prefix("user-")
        .and_then(|id| id.parse::<u64>().ok());
    match id.and_then(|id| Some((id, world.people.get(&id)?))) {
        Some((id, login)) => Json(json!({"id": id, "login": login})).into_response(),
        None => StatusCode::UNAUTHORIZED.into_response(),
    }
}

async fn installation(
    State(world): State<Shared>,
    Segment(id): Segment<String>,
    headers: HeaderMap,
) -> Response {
    let mut world = world.lock().unwrap();
    if world.down {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let mut validation = Validation::new(Algorithm::RS256);
    validation.set_issuer(&[APP]);
    validation.set_required_spec_claims(&["exp", "iat", "iss"]);
    let proof = jsonwebtoken::decode::<Value>(&bearer(&headers), &world.app, &validation);
    if proof.is_err() || id != INSTALLATION {
        let message = json!({"message": "A JSON web token could not be decoded"});
        return (StatusCode::UNAUTHORIZED, Json(message)).into_response();
    }
    world.proofs += 1;
    (
        StatusCode::CREATED,
        Json(json!({"token": "installation-token"})),
    )
        .into_response()
}

async fn account(
    State(world): State<Shared>,
    Segment(id): Segment<u64>,
    headers: HeaderMap,
) -> Response {
    let world = world.lock().unwrap();
    installed!(world, headers);
    match world.people.get(&id) {
        Some(login) => Json(json!({"id": id, "login": login})).into_response(),
        None => not_found(),
    }
}

async fn team_by_name(
    State(world): State<Shared>,
    Segment((organization, slug)): Segment<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let world = world.lock().unwrap();
    installed!(world, headers);
    let found = world.teams.iter().find(|(_, team)| team.slug == slug);
    match found.filter(|_| organization == world.organization.0) {
        Some((id, _)) => {
            Json(json!({"id": id, "slug": slug, "organization": {"id": world.organization.1}}))
                .into_response()
        }
        None => not_found(),
    }
}

async fn team_by_id(
    State(world): State<Shared>,
    Segment((organization, team)): Segment<(u64, u64)>,
    headers: HeaderMap,
) -> Response {
    let world = world.lock().unwrap();
    installed!(world, headers);
    match world
        .teams
        .get(&team)
        .filter(|_| organization == world.organization.1)
    {
        Some(found) => Json(json!({"id": team, "slug": found.slug})).into_response(),
        None => not_found(),
    }
}

async fn membership(
    State(world): State<Shared>,
    Segment((organization, team, login)): Segment<(u64, u64, String)>,
    headers: HeaderMap,
) -> Response {
    let world = world.lock().unwrap();
    installed!(world, headers);
    let person = world.people.iter().find(|(_, name)| **name == login);
    let team = world
        .teams
        .get(&team)
        .filter(|_| organization == world.organization.1);
    match (person, team) {
        (Some((id, _)), Some(team)) if team.members.contains(id) => {
            Json(json!({"state": "active", "role": "member"})).into_response()
        }
        _ => not_found(),
    }
}

async fn document(State(world): State<Shared>, Segment(name): Segment<String>) -> Response {
    let mut world = world.lock().unwrap();
    *world.fetched.entry(name.clone()).or_default() += 1;
    match world.documents.get(&name) {
        Some((status, kind, body)) => (
            StatusCode::from_u16(*status).unwrap(),
            [(header::CONTENT_TYPE, kind.clone())],
            body.clone(),
        )
            .into_response(),
        None => not_found(),
    }
}

/// Serves the stand-in on a port of this machine, and gives its address.
pub async fn serve(world: Shared) -> String {
    let router = Router::new()
        .route("/login/oauth/authorize", get(sign_in))
        .route("/login/oauth/access_token", post(exchange))
        .route("/user", get(user))
        .route("/app/installations/{id}/access_tokens", post(installation))
        .route("/user/{id}", get(account))
        .route("/orgs/{organization}/teams/{slug}", get(team_by_name))
        .route("/organizations/{organization}/team/{team}", get(team_by_id))
        .route(
            "/organizations/{organization}/team/{team}/memberships/{login}",
            get(membership),
        )
        .route("/documents/{name}", get(document))
        .with_state(world);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    address
}
