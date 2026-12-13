//! The registration of a new GitHub App from a manifest at an issuer that has none yet
//! (#418, ADR 0014), against AWS's emulator and a stand-in for GitHub on loopback. The
//! operator's wizard writes the one-time link into the issuer's table; these tests write it
//! as it does.
#![cfg(target_os = "linux")]

mod world;

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use aws_sdk_kms::types::{KeySpec, KeyUsageType, OriginType};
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
use world::Emulator;
use zae_tunnel_issuer::{
    Issuer, Settings,
    keys::Key,
    setup::{self, Setup},
    store::Store,
};

const ORGANIZATION: &str = "example-org";
const PARAMETER: &str = "/zae-tunnel/github-app-client-secret";
const SECRET: &str = "stand-in-client-secret-5e1c";
const TABLE: &str = "issuer";
const ISSUER: &str = "https://issuer.example.test";

/// What the stand-in for GitHub was asked, and how it answers.
#[derive(Default)]
struct Asked {
    codes: Vec<String>,
    jwts: Vec<String>,
}

#[derive(Clone)]
struct Hub {
    pem: String,
    /// Members laid over the App GitHub answers with.
    app: Arc<Mutex<Value>>,
    installation: Arc<Mutex<Option<Value>>>,
    asked: Arc<Mutex<Asked>>,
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
        "webhook_secret": null,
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

/// An issuer in setup mode, its table and its empty App key, and GitHub.
struct World {
    emulator: Emulator,
    issuer: Issuer,
    store: Store,
    hub: Hub,
    key: String,
    private: PrivateKey,
    github: String,
}

/// What an issuer answered.
struct Answered {
    status: u16,
    body: String,
    location: Option<String>,
    cookie: Option<String>,
}

impl World {
    async fn start() -> World {
        World::open(|_| ()).await
    }

    async fn open(change: impl FnOnce(&mut Settings)) -> World {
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
        let issuer = Issuer::new(&emulator.config, settings).await.unwrap();
        World {
            store: Store::new(dynamodb, TABLE),
            emulator,
            issuer,
            hub,
            key,
            private,
            github,
        }
    }

    async fn ask(&self, method: &str, path: &str, cookie: Option<&str>) -> Answered {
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

    async fn get(&self, path: &str, cookie: Option<&str>) -> Answered {
        self.ask("GET", path, cookie).await
    }

    /// A link the operator's wizard writes, and its token.
    async fn link(&self, again: bool) -> String {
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
    async fn open_link(&self, token: &str) -> (String, Answered) {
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
    fn form(&self, page: &str) -> (String, Value) {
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

    async fn result(&self) -> Value {
        let kept = self.store.kept(setup::RESULT, setup::APP).await.unwrap();
        kept.unwrap_or(Value::Null)
    }

    /// The parameter's value, where there is one.
    async fn parameter(&self) -> Option<String> {
        let ssm = aws_sdk_ssm::Client::new(&self.emulator.config);
        let read = ssm.get_parameter().name(PARAMETER).with_decryption(true);
        read.send().await.ok()?.parameter?.value
    }

    async fn key_state(&self) -> String {
        let kms = aws_sdk_kms::Client::new(&self.emulator.config);
        let described = kms.describe_key().key_id(&self.key).send().await.unwrap();
        let state = described.key_metadata.unwrap().key_state.unwrap();
        state.as_str().to_owned()
    }

    fn exchanged(&self) -> Vec<String> {
        self.hub.asked.lock().unwrap().codes.clone()
    }

    /// Whether KMS signs as the App's key does.
    async fn signs_as_the_app(&self) -> bool {
        let kms = aws_sdk_kms::Client::new(&self.emulator.config);
        let message = b"a JWT's header and claims";
        let signature = Key::new(kms, &self.key).sign(message).await.unwrap();
        let verifying = VerifyingKey::<Sha256>::new(self.private.to_public_key());
        let signature = Signature::try_from(&signature[..]).unwrap();
        verifying.verify(message, &signature).is_ok()
    }
}

fn rand() -> u64 {
    let mut bytes = [0; 8];
    getrandom::fill(&mut bytes).unwrap();
    u64::from_le_bytes(bytes)
}

/// The value of an attribute of the page, with its entities undone.
fn attribute(page: &str, name: &str) -> String {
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
fn back(code: &str, state: &str) -> String {
    format!("{}?code={code}&state={state}", setup::CALLBACK)
}

#[tokio::test]
async fn a_registration_stores_both_credentials_and_says_where_the_app_is_installed() {
    let world = World::start().await;
    let token = world.link(false).await;
    let (cookie, page) = world.open_link(&token).await;
    assert_eq!(page.status, 200, "{}", page.body);
    let (state, mut manifest) = world.form(&page.body);
    manifest.as_object_mut().unwrap().remove("description");
    assert_eq!(
        manifest,
        json!({
            "name": "zae-tunnel-example-org",
            "url": ISSUER,
            "redirect_url": format!("{ISSUER}/setup/github/callback"),
            "callback_urls": [format!("{ISSUER}/github/callback")],
            "hook_attributes": {"url": format!("{ISSUER}/github/webhook"), "active": false},
            "public": false,
            "default_permissions": {"members": "read"},
            "default_events": [],
        })
    );
    assert!(page.body.contains(&format!("{ISSUER}/github/callback")));

    let returned = world.get(&back("the-code", &state), Some(&cookie)).await;
    // Away from the address that holds the code.
    assert_eq!(returned.status, 303, "{}", returned.body);
    assert_eq!(returned.location.as_deref(), Some(setup::PAGE));
    assert_eq!(world.parameter().await.as_deref(), Some(SECRET));
    assert_eq!(world.key_state().await, "Enabled");
    assert!(world.signs_as_the_app().await);
    let result = world.result().await;
    assert_eq!(result["status"], "registered");
    assert_eq!(result["appId"], "424242");
    assert_eq!(result["clientId"], "Iv23liExampleClient");
    assert_eq!(result["slug"], "zae-tunnel-example-org");
    assert_eq!(result["key"], world.key);
    assert_eq!(result["parameter"], PARAMETER);

    // The page a browser then has: the App's installation, asked for with its own key.
    let status = world.get(setup::PAGE, Some(&cookie)).await;
    assert!(
        status
            .body
            .contains("/apps/zae-tunnel-example-org/installations/new"),
        "{}",
        status.body
    );
    let checked = format!("{}?installed", setup::PAGE);
    let early = world.get(&checked, Some(&cookie)).await;
    assert!(early.body.contains("not installed yet"), "{}", early.body);
    *world.hub.installation.lock().unwrap() = Some(json!({
        "id": 7007, "app_id": 424242, "target_type": "Organization",
        "account": {"login": "Example-Org", "type": "Organization"},
        "permissions": {"members": "read", "metadata": "read"},
    }));
    let found = world.get(&checked, Some(&cookie)).await;
    assert_eq!(found.status, 200, "{}", found.body);
    assert_eq!(world.result().await["installationId"], "7007");

    // No secret, key or code is in any page, record or redirect.
    let records = world
        .store
        .kept::<Value>(setup::RESULT, setup::APP)
        .await
        .unwrap()
        .unwrap()
        .to_string();
    let jwts = world.hub.asked.lock().unwrap().jwts.clone();
    for text in [
        &page.body,
        &returned.body,
        &status.body,
        &found.body,
        &records,
    ] {
        assert!(!text.contains(SECRET), "{text}");
        assert!(!text.contains("PRIVATE KEY"), "{text}");
        assert!(!text.contains("the-code"), "{text}");
        for jwt in &jwts {
            assert!(!text.contains(jwt.as_str()), "{text}");
        }
    }
}

#[tokio::test]
async fn outside_setup_mode_the_setup_paths_are_not_found_and_no_code_is_exchanged() {
    for app in [false, true] {
        let world = World::open(|settings| {
            if app {
                settings.github = Some(zae_tunnel_issuer::github::App {
                    web: Url::parse("http://127.0.0.1:1/").unwrap(),
                    api: Url::parse("http://127.0.0.1:1/").unwrap(),
                    id: "424242".to_owned(),
                    client_id: "Iv1.configured".to_owned(),
                    client_secret: "configured".to_owned(),
                    installation: "7".to_owned(),
                    key: settings.setup.as_ref().unwrap().key.clone(),
                });
            } else {
                settings.setup = None;
            }
        })
        .await;
        let token = world.link(false).await;
        for method in ["GET", "POST", "OPTIONS"] {
            for path in [
                setup::PAGE.to_owned(),
                format!("{}?link={token}", setup::PAGE),
                back("a-code", "a-state"),
            ] {
                let answer = world.ask(method, &path, None).await;
                assert_eq!(answer.status, 404, "{method} {path} with an App: {app}");
            }
        }
        assert_eq!(world.exchanged(), Vec::<String>::new());
    }
}

#[tokio::test]
async fn a_link_opens_once_and_a_return_is_taken_once_from_the_browser_that_opened_it() {
    let world = World::start().await;
    let gone = |answer: &Answered| (400..500).contains(&answer.status);

    // A link that does not exist, and one that has been used.
    let none = world.get(&format!("{}?link=none", setup::PAGE), None).await;
    assert!(gone(&none) && none.cookie.is_none(), "{}", none.body);
    let token = world.link(false).await;
    let (cookie, page) = world.open_link(&token).await;
    let again = world
        .get(&format!("{}?link={token}", setup::PAGE), None)
        .await;
    assert!(gone(&again) && again.cookie.is_none(), "{}", again.body);
    // The page without the cookie of a link.
    let bare = world.get(setup::PAGE, None).await;
    assert!(gone(&bare), "{}", bare.body);

    let (state, _) = world.form(&page.body);
    // A return with a state that is not this page's, or from no browser of a link: it
    // spends the state it names and nothing else.
    let forged = world
        .get(&back("forged", "another-state"), Some(&cookie))
        .await;
    assert!(gone(&forged), "{}", forged.body);
    let other = world.get(&back("stolen", &state), Some("x=y")).await;
    assert!(gone(&other), "{}", other.body);
    assert_eq!(world.exchanged(), Vec::<String>::new());
    assert_eq!(world.parameter().await, None);
    assert_eq!(world.key_state().await, "PendingImport");

    // A page reloaded gives a state of its own, which is taken once.
    let page = world.get(setup::PAGE, Some(&cookie)).await;
    let (state, _) = world.form(&page.body);
    let taken = world.get(&back("the-code", &state), Some(&cookie)).await;
    assert_eq!(taken.status, 303, "{}", taken.body);
    let replayed = world.get(&back("the-code", &state), Some(&cookie)).await;
    assert!(gone(&replayed), "{}", replayed.body);
    assert_eq!(world.exchanged(), ["the-code"]);
}

#[tokio::test]
async fn a_link_past_its_life_opens_nothing() {
    let world = World::start().await;
    world
        .store
        .keep(
            setup::LINK,
            "expired",
            &json!({"again": false}),
            Duration::ZERO,
        )
        .await
        .unwrap();
    // A record's end is a whole second, the one after it was made.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let answer = world
        .get(&format!("{}?link=expired", setup::PAGE), None)
        .await;
    assert!((400..500).contains(&answer.status), "{}", answer.body);
    assert!(answer.cookie.is_none());
}

#[tokio::test]
async fn an_app_that_is_not_the_organisations_or_has_more_than_members_read_is_refused_with_nothing_written()
 {
    for (app, why) in [
        (
            json!({"owner": {"login": "someone-else", "type": "Organization"}}),
            "belongs to",
        ),
        (
            json!({"owner": {"login": ORGANIZATION, "type": "User"}}),
            "belongs to",
        ),
        (json!({"permissions": {"members": "write"}}), "permissions"),
        (
            json!({"permissions": {"members": "read", "contents": "read"}}),
            "permissions",
        ),
        (json!({"events": ["push"]}), "events"),
        (
            json!({"external_url": "https://elsewhere.example.com"}),
            "homepage",
        ),
    ] {
        let world = World::start().await;
        *world.hub.app.lock().unwrap() = app;
        let token = world.link(false).await;
        let (cookie, page) = world.open_link(&token).await;
        let (state, _) = world.form(&page.body);
        let returned = world.get(&back("the-code", &state), Some(&cookie)).await;
        assert_eq!(returned.status, 303, "{why}");
        let result = world.result().await;
        assert_eq!(result["status"], "refused", "{why}");
        assert!(
            result["problem"].as_str().unwrap().contains(why),
            "{result}"
        );
        assert_eq!(result.get("appId"), None, "{why}");
        assert_eq!(world.parameter().await, None, "{why}");
        assert_eq!(world.key_state().await, "PendingImport", "{why}");
    }
}

#[tokio::test]
async fn a_write_that_fails_leaves_the_other_written_and_nothing_written_over() {
    // The parameter appears while the operator is at GitHub.
    let world = World::start().await;
    let token = world.link(false).await;
    let (cookie, page) = world.open_link(&token).await;
    let (state, _) = world.form(&page.body);
    let ssm = aws_sdk_ssm::Client::new(&world.emulator.config);
    ssm.put_parameter()
        .name(PARAMETER)
        .value("another-app-s-secret")
        .r#type(aws_sdk_ssm::types::ParameterType::SecureString)
        .send()
        .await
        .unwrap();
    world.get(&back("the-code", &state), Some(&cookie)).await;
    let result = world.result().await;
    assert_eq!(result["status"], "incomplete", "{result}");
    assert_eq!(result["secretStored"], false);
    assert_eq!(result["keyImported"], true);
    assert_eq!(result["appId"], "424242");
    assert_eq!(
        world.parameter().await.as_deref(),
        Some("another-app-s-secret")
    );
    assert!(world.signs_as_the_app().await);

    // The key cannot take it: the secret is stored all the same.
    let world = World::start().await;
    let token = world.link(false).await;
    let (cookie, page) = world.open_link(&token).await;
    let (state, _) = world.form(&page.body);
    let kms = aws_sdk_kms::Client::new(&world.emulator.config);
    kms.schedule_key_deletion()
        .key_id(&world.key)
        .pending_window_in_days(7)
        .send()
        .await
        .unwrap();
    world.get(&back("the-code", &state), Some(&cookie)).await;
    let result = world.result().await;
    assert_eq!(result["status"], "incomplete", "{result}");
    assert_eq!(result["secretStored"], true);
    assert_eq!(result["keyImported"], false);
    assert_eq!(world.parameter().await.as_deref(), Some(SECRET));
}

#[tokio::test]
async fn another_app_is_registered_only_where_the_operator_asks_after_one_may_exist() {
    let world = World::start().await;
    let token = world.link(false).await;
    let (cookie, page) = world.open_link(&token).await;
    let (state, _) = world.form(&page.body);
    // GitHub made it and the exchange failed.
    world.get(&back("lost-code", &state), Some(&cookie)).await;
    assert_eq!(world.result().await["status"], "lost");

    let token = world.link(false).await;
    let (_, refused) = world.open_link(&token).await;
    assert!(!refused.body.contains("<form"), "{}", refused.body);
    assert!(refused.body.contains("wizard"), "{}", refused.body);

    let token = world.link(true).await;
    let (_, offered) = world.open_link(&token).await;
    assert!(offered.body.contains("<form"), "{}", offered.body);

    // Once an App is registered, no link offers another: not even one that asks.
    let token = world.link(true).await;
    let (cookie, page) = world.open_link(&token).await;
    let (state, _) = world.form(&page.body);
    world.get(&back("the-code", &state), Some(&cookie)).await;
    let token = world.link(true).await;
    let (_, registered) = world.open_link(&token).await;
    assert!(!registered.body.contains("<form"), "{}", registered.body);
    assert!(
        registered.body.contains("installations/new"),
        "{}",
        registered.body
    );
    assert_eq!(world.exchanged(), ["lost-code", "the-code"]);
}

// An issuer set up again, with a new key, is not held to what became of an App before.
#[tokio::test]
async fn a_record_of_a_registration_with_another_key_counts_for_nothing() {
    let world = World::start().await;
    world
        .store
        .keep(
            setup::RESULT,
            setup::APP,
            &json!({
                "status": "registered", "key": "arn:aws:kms:us-east-1:111122223333:key/an-old-one",
                "parameter": PARAMETER, "appId": "1", "slug": "old", "secretStored": true,
                "keyImported": true,
            }),
            Duration::from_secs(3600),
        )
        .await
        .unwrap();
    let token = world.link(false).await;
    let (cookie, page) = world.open_link(&token).await;
    assert!(page.body.contains("<form"), "{}", page.body);
    let (state, _) = world.form(&page.body);
    world.get(&back("the-code", &state), Some(&cookie)).await;
    assert_eq!(world.result().await["appId"], "424242");
}
