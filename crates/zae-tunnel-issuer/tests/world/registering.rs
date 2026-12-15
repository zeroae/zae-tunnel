//! An issuer in setup mode (#418, ADR-0000-001), on the emulator, with a stand-in for GitHub,
//! and the browser of the operator who opened a link.

// Each test program uses a part of it.
#![allow(dead_code)]

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use aws_sdk_kms::types::{KeySpec, KeyUsageType, OriginType};
use aws_smithy_runtime_api::{
    client::{
        http::{
            HttpClient, HttpConnector, HttpConnectorFuture, HttpConnectorSettings,
            SharedHttpClient, SharedHttpConnector,
        },
        orchestrator::{HttpRequest, HttpResponse},
        runtime_components::RuntimeComponents,
    },
    http::StatusCode as Answering,
};
use aws_smithy_types::body::SdkBody;
use axum::{
    Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use lambda_http::Body;
use rsa::{
    PrivateKey,
    pkcs1::{EncodeRsaPrivateKey, LineEnding},
    pkcs1v15::{Signature, VerifyingKey},
    signature::Verifier,
};
use serde_json::{Value, json};
use sha2::Sha256;
use url::Url;
use zae_tunnel_issuer::{
    Issuer, Settings,
    keys::Key,
    setup::{self, Setup},
    store::Store,
};

use crate::world::Emulator;

pub const ORGANIZATION: &str = "example-org";
pub const PARAMETER: &str = "/zae-tunnel/github-app-client-secret";
pub const SECRET: &str = "stand-in-client-secret-5e1c";
pub const TABLE: &str = "issuer";
pub const ISSUER: &str = "https://issuer.example.test";

/// What the stand-in for GitHub was asked, and how it answers.
#[derive(Default)]
pub struct Asked {
    pub codes: Vec<String>,
    pub jwts: Vec<String>,
}

#[derive(Clone)]
pub struct Hub {
    pub pem: String,
    /// Members laid over the App GitHub answers with.
    pub app: Arc<Mutex<Value>>,
    pub installation: Arc<Mutex<Option<Value>>>,
    pub asked: Arc<Mutex<Asked>>,
}

async fn conversions(State(hub): State<Hub>, Path(code): Path<String>) -> (StatusCode, String) {
    let mut asked = hub.asked.lock().unwrap();
    let first = !asked.codes.contains(&code);
    asked.codes.push(code.clone());
    if !first || code.starts_with("lost") {
        return (StatusCode::NOT_FOUND, "{}".to_owned());
    }
    let mut app = json!({
        "id": 424242,
        "slug": "zae-tunnel-example-org",
        "client_id": "Iv23liExampleClient",
        "client_secret": SECRET,
        "webhook_secret": "It's a Secret to Everybody",
        "pem": hub.pem,
        "owner": {"login": ORGANIZATION, "type": "Organization"},
        "permissions": {"members": "read", "metadata": "read"},
        "events": [],
        "external_url": ISSUER,
        "html_url": "https://github.com/apps/zae-tunnel-example-org",
    });
    for (name, value) in hub.app.lock().unwrap().as_object().into_iter().flatten() {
        app[name] = value.clone();
    }
    (StatusCode::CREATED, app.to_string())
}

async fn installed(State(hub): State<Hub>, headers: HeaderMap) -> (StatusCode, String) {
    let jwt = headers["authorization"].to_str().unwrap();
    let jwt = jwt.strip_prefix("Bearer ").unwrap().to_owned();
    hub.asked.lock().unwrap().jwts.push(jwt);
    match hub.installation.lock().unwrap().clone() {
        Some(found) => (StatusCode::OK, found.to_string()),
        None => (StatusCode::NOT_FOUND, "{}".to_owned()),
    }
}

/// What the issuer asks of AWS, watched on its way to the emulator: the registration's
/// record as each credential is about to be written, and a signature KMS is made to refuse.
#[derive(Clone, Default)]
pub struct Watched {
    pub at_writes: Arc<Mutex<Vec<Value>>>,
    pub refuse_a_sign: Arc<AtomicBool>,
}

struct Watching<T> {
    emulator: T,
    watched: Watched,
    store: Store,
}

impl<T> std::fmt::Debug for Watching<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Watching")
    }
}

impl HttpClient for Watching<SharedHttpClient> {
    fn http_connector(
        &self,
        settings: &HttpConnectorSettings,
        components: &RuntimeComponents,
    ) -> SharedHttpConnector {
        SharedHttpConnector::new(Watching {
            emulator: self.emulator.http_connector(settings, components),
            watched: self.watched.clone(),
            store: self.store.clone(),
        })
    }
}

impl HttpConnector for Watching<SharedHttpConnector> {
    fn call(&self, request: HttpRequest) -> HttpConnectorFuture {
        let target = request.headers().get("x-amz-target").unwrap_or_default();
        if target == "TrentService.Sign" && self.watched.refuse_a_sign.swap(false, Ordering::SeqCst)
        {
            let status = Answering::try_from(400).expect("a status");
            let body = SdkBody::from(r#"{"__type":"KMSInternalException"}"#);
            return HttpConnectorFuture::ready(Ok(HttpResponse::new(status, body)));
        }
        let writes = ["AmazonSSM.PutParameter", "TrentService.ImportKeyMaterial"];
        if !writes.contains(&target) {
            return self.emulator.call(request);
        }
        let (emulator, watched) = (self.emulator.clone(), self.watched.clone());
        let store = self.store.clone();
        HttpConnectorFuture::new(async move {
            let record = store.kept::<Value>(setup::RESULT, setup::APP).await;
            watched
                .at_writes
                .lock()
                .unwrap()
                .push(record.unwrap().unwrap_or(Value::Null));
            emulator.call(request).await
        })
    }
}

/// An issuer in setup mode, its table and its empty App key, and GitHub.
pub struct World {
    pub emulator: Emulator,
    pub issuer: Issuer,
    pub store: Store,
    pub hub: Hub,
    pub key: String,
    pub private: PrivateKey,
    pub github: String,
    pub watched: Watched,
}

/// What an issuer answered.
pub struct Answered {
    pub status: u16,
    pub body: String,
    pub location: Option<String>,
    pub cookie: Option<String>,
}

impl World {
    pub async fn start() -> World {
        World::open(|_| ()).await
    }

    pub async fn open(change: impl FnOnce(&mut Settings)) -> World {
        let emulator = Emulator::start();
        let dynamodb = emulator.table(TABLE).await;
        let token_key = emulator.key().await;
        let kms = aws_sdk_kms::Client::new(&emulator.config);
        let made = kms
            .create_key()
            .origin(OriginType::External)
            .key_spec(KeySpec::Rsa2048)
            .key_usage(KeyUsageType::SignVerify)
            .send()
            .await
            .unwrap();
        let key = made.key_metadata.unwrap().arn.unwrap();

        let private = PrivateKey::new(&mut rsa::rand_core::UnwrapErr(getrandom::SysRng), 2048);
        let private = private.unwrap();
        let pem = private.to_pkcs1_pem(LineEnding::LF).unwrap().to_string();
        let hub = Hub {
            pem,
            app: Arc::new(Mutex::new(json!({}))),
            installation: Arc::new(Mutex::new(None)),
            asked: Arc::default(),
        };
        let router = Router::new()
            .route("/app-manifests/{code}/conversions", post(conversions))
            .route("/orgs/{organization}/installation", get(installed))
            .with_state(hub.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let github = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

        let at = Url::parse(&format!("{github}/")).unwrap();
        let mut settings = Settings {
            address: ISSUER.to_owned(),
            table: TABLE.to_owned(),
            token_keys: vec![token_key],
            setup: Some(Setup {
                web: at.clone(),
                api: at,
                organization: ORGANIZATION.to_owned(),
                key: key.clone(),
                parameter: PARAMETER.to_owned(),
            }),
            ..Settings::default()
        };
        change(&mut settings);
        let watched = Watched::default();
        let watching = Watching {
            emulator: emulator.config.http_client().expect("a client"),
            watched: watched.clone(),
            store: Store::new(dynamodb.clone(), TABLE),
        };
        let config = emulator.config.to_builder().http_client(watching).build();
        let issuer = Issuer::new(&config, settings).await.unwrap();
        World {
            store: Store::new(dynamodb, TABLE),
            emulator,
            issuer,
            hub,
            key,
            private,
            github,
            watched,
        }
    }

    pub async fn ask(&self, method: &str, path: &str, cookie: Option<&str>) -> Answered {
        let mut request = http::Request::builder()
            .method(method)
            .uri(format!("{ISSUER}{path}"));
        if let Some(cookie) = cookie {
            request = request.header("cookie", cookie);
        }
        let answer = self.issuer.handle(request.body(Body::Empty).unwrap()).await;
        let header = |name: &str| {
            let value = answer.headers().get(name)?;
            Some(value.to_str().unwrap().to_owned())
        };
        let (location, cookie) = (header("location"), header("set-cookie"));
        Answered {
            status: answer.status().as_u16(),
            location,
            cookie: cookie.map(|cookie| cookie.split(';').next().unwrap().to_owned()),
            body: String::from_utf8(answer.body().to_vec()).unwrap(),
        }
    }

    pub async fn get(&self, path: &str, cookie: Option<&str>) -> Answered {
        self.ask("GET", path, cookie).await
    }

    /// A link the operator's wizard writes, and its token.
    pub async fn link(&self, again: bool) -> String {
        let token = format!("a-token-{}", rand());
        self.store
            .keep(
                setup::LINK,
                &token,
                &json!({"again": again}),
                Duration::from_secs(3600),
            )
            .await
            .unwrap();
        token
    }

    /// A browser that opens a link: its cookie, and the page it is shown.
    pub async fn open_link(&self, token: &str) -> (String, Answered) {
        let opened = self
            .get(&format!("{}?link={token}", setup::PAGE), None)
            .await;
        assert_eq!(opened.status, 303, "{}", opened.body);
        assert_eq!(opened.location.as_deref(), Some(setup::PAGE));
        let cookie = opened.cookie.expect("a cookie");
        let page = self.get(setup::PAGE, Some(&cookie)).await;
        (cookie, page)
    }

    /// The `state` and the manifest in the form of a registration page.
    pub fn form(&self, page: &str) -> (String, Value) {
        let action = attribute(page, "action");
        assert!(
            action.starts_with(&format!(
                "{}/organizations/{ORGANIZATION}/settings/apps/new?state=",
                self.github
            )),
            "{action}"
        );
        let state = action.rsplit('=').next().unwrap().to_owned();
        let manifest = serde_json::from_str(&attribute(page, "name=\"manifest\" value")).unwrap();
        (state, manifest)
    }

    pub async fn result(&self) -> Value {
        let kept = self.store.kept(setup::RESULT, setup::APP).await.unwrap();
        kept.unwrap_or(Value::Null)
    }

    /// The parameter's value, where there is one.
    pub async fn parameter(&self) -> Option<String> {
        let ssm = aws_sdk_ssm::Client::new(&self.emulator.config);
        let read = ssm.get_parameter().name(PARAMETER).with_decryption(true);
        read.send().await.ok()?.parameter?.value
    }

    pub async fn key_state(&self) -> String {
        let kms = aws_sdk_kms::Client::new(&self.emulator.config);
        let described = kms.describe_key().key_id(&self.key).send().await.unwrap();
        let state = described.key_metadata.unwrap().key_state.unwrap();
        state.as_str().to_owned()
    }

    pub fn exchanged(&self) -> Vec<String> {
        self.hub.asked.lock().unwrap().codes.clone()
    }

    /// The lines of the App's private key, as its PEM holds them.
    pub fn pem_lines(&self) -> Vec<String> {
        let lines = self.hub.pem.lines().filter(|line| line.len() == 64);
        lines.map(str::to_owned).collect()
    }

    /// Whether KMS signs as the App's key does.
    pub async fn signs_as_the_app(&self) -> bool {
        let kms = aws_sdk_kms::Client::new(&self.emulator.config);
        let message = b"a JWT's header and claims";
        let signature = Key::new(kms, &self.key).sign(message).await.unwrap();
        let verifying = VerifyingKey::<Sha256>::new(self.private.to_public_key());
        let signature = Signature::try_from(&signature[..]).unwrap();
        verifying.verify(message, &signature).is_ok()
    }
}

pub fn rand() -> u64 {
    let mut bytes = [0; 8];
    getrandom::fill(&mut bytes).unwrap();
    u64::from_le_bytes(bytes)
}

/// The value of an attribute of the page, with its entities undone.
pub fn attribute(page: &str, name: &str) -> String {
    let start = page
        .find(&format!("{name}=\""))
        .unwrap_or_else(|| panic!("no {name} in {page}"))
        + name.len()
        + 2;
    let end = start + page[start..].find('"').unwrap();
    page[start..end]
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// The callback GitHub sends a browser to.
pub fn back(code: &str, state: &str) -> String {
    format!("{}?code={code}&state={state}", setup::CALLBACK)
}

/// As the issuer records the browser of a cookie.
pub fn digest(secret: &str) -> String {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use sha2::Digest;
    URL_SAFE_NO_PAD.encode(Sha256::digest(secret.as_bytes()))
}
