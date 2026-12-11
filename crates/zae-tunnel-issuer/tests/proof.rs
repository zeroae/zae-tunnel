//! PROTOTYPE (issue #352). The proof's points that need no real GitHub and no AWS
//! account, run against stand-ins on loopback. Each check prints what was seen:
//!
//!   cargo test -p zae-tunnel-issuer -- --nocapture

#![cfg(target_os = "linux")]

mod world;

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::Duration,
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use http::{Method, StatusCode, header};
use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use lambda_http::{Body, Request, Response};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;
use world::{APP, CLIENT_ID, CLIENT_SECRET, Emulator, INSTALLATION, Shared, Team, World};
use zae_tunnel_issuer::{
    Issuer, Policy,
    github::{App, GitHub},
    keys::{Key, TokenKey},
    store::Store,
};

const ISSUER: &str = "https://issuer.example.test";
const A: &str = "https://a.example.test";
const B: &str = "https://b.example.test";
/// Where the clients' documents are listed. The stand-in serves them.
const DOCUMENTS: &str = "https://clients.example.test/documents/";
const CLI: &str = "https://clients.example.test/documents/cli.json";
const PAGE: &str = "https://clients.example.test/documents/page.json";
const CLI_REDIRECT: &str = "http://127.0.0.1:53999/callback";
const PAGE_REDIRECT: &str = "https://clients.example.test/";

const ALICE: u64 = 1001;
const BOB: u64 = 1002;
const CAROL: u64 = 1003;
const TEAM_A: u64 = 501;
const TEAM_B: u64 = 502;

fn document(id: &str, redirect: &str) -> (u16, String, String) {
    let body = json!({
        "client_id": id,
        "client_name": "zae-tunnel (proof)",
        "redirect_uris": [redirect],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
        "scope": "tunnels",
    });
    (200, "application/json".to_owned(), body.to_string())
}

struct Proof {
    issuer: Issuer,
    world: Shared,
    emulator: Emulator,
    token_key: String,
}

/// What the token endpoint answered.
struct Answer {
    status: StatusCode,
    body: Value,
}

impl Answer {
    fn access(&self) -> &str {
        self.body["access_token"].as_str().expect("an access token")
    }

    fn refresh(&self) -> String {
        self.body["refresh_token"]
            .as_str()
            .expect("a refresh token")
            .to_owned()
    }

    fn error(&self) -> &str {
        self.body["error"].as_str().unwrap_or_default()
    }
}

fn request(method: Method, target: &str, body: &str) -> Request {
    let request = http::Request::builder().method(method).uri(target);
    let request = request.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    request.body(Body::Text(body.to_owned())).unwrap()
}

fn text(answer: &Response<Body>) -> String {
    String::from_utf8_lossy(answer.body()).into_owned()
}

fn location(answer: &Response<Body>) -> Url {
    assert_eq!(answer.status(), StatusCode::FOUND, "{}", text(answer));
    let location = answer.headers()[header::LOCATION].to_str().unwrap();
    Url::parse(location).unwrap()
}

fn parameter(url: &Url, name: &str) -> Option<String> {
    let mut pairs = url.query_pairs();
    pairs
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

fn form(pairs: &[(&str, &str)]) -> String {
    let mut form = url::form_urlencoded::Serializer::new(String::new());
    for (key, value) in pairs {
        form.append_pair(key, value);
    }
    form.finish()
}

fn claims(token: &str) -> (Value, Value) {
    let mut parts = token.split('.');
    let mut part = || {
        let bytes = URL_SAFE_NO_PAD.decode(parts.next().unwrap()).unwrap();
        serde_json::from_slice::<Value>(&bytes).unwrap()
    };
    (part(), part())
}

impl Proof {
    async fn new(policy: Value) -> Proof {
        let emulator = Emulator::start();
        Proof::with(emulator, policy, None).await
    }

    /// An issuer over the emulator, with its own table, App key and world, and the
    /// token keys given or one new one.
    async fn with(emulator: Emulator, policy: Value, token_keys: Option<Vec<String>>) -> Proof {
        let table = format!("issuer-{}", uuid_like());
        let dynamodb = emulator.table(&table).await;
        let (app_key, app_public) = emulator.key().await;
        let token_keys = match token_keys {
            Some(keys) => keys,
            None => vec![emulator.key().await.0],
        };
        let world = Arc::new(Mutex::new(World {
            organization: ("zae-proof".to_owned(), 77),
            people: HashMap::from([
                (ALICE, "alice".to_owned()),
                (BOB, "bob".to_owned()),
                (CAROL, "carol".to_owned()),
            ]),
            teams: HashMap::from([
                (
                    TEAM_A,
                    Team {
                        slug: "tunnel-a".to_owned(),
                        members: HashSet::from([ALICE]),
                    },
                ),
                (
                    TEAM_B,
                    Team {
                        slug: "tunnel-b".to_owned(),
                        members: HashSet::from([BOB]),
                    },
                ),
            ]),
            down: false,
            at_browser: ALICE,
            app: app_public,
            proofs: 0,
            documents: HashMap::from([
                (
                    "cli.json".to_owned(),
                    document(CLI, "http://127.0.0.1:1/callback"),
                ),
                ("page.json".to_owned(), document(PAGE, PAGE_REDIRECT)),
            ]),
            fetched: HashMap::new(),
        }));
        let github = world::serve(Arc::clone(&world)).await;
        let kms = aws_sdk_kms::Client::new(&emulator.config);
        let mut keys = Vec::new();
        for id in &token_keys {
            keys.push(TokenKey::read(Key::new(kms.clone(), id)).await.unwrap());
        }
        let app = App {
            web: Url::parse(&github).unwrap(),
            api: Url::parse(&github).unwrap(),
            id: APP.to_owned(),
            client_id: CLIENT_ID.to_owned(),
            client_secret: CLIENT_SECRET.to_owned(),
            installation: INSTALLATION.to_owned(),
            key: Key::new(kms, app_key),
        };
        let policy: Policy = serde_json::from_value(policy).unwrap();
        let store = Store::new(dynamodb, table);
        let github_client = GitHub::new(app).unwrap();
        let mut issuer = Issuer::new(ISSUER, policy, store, keys, github_client)
            .await
            .unwrap();
        issuer.fetch_documents_from(DOCUMENTS, &format!("{github}documents/"));
        Proof {
            issuer,
            world,
            emulator,
            token_key: token_keys[0].clone(),
        }
    }

    async fn get(&self, target: &str) -> Response<Body> {
        self.issuer.handle(request(Method::GET, target, "")).await
    }

    async fn json(&self, target: &str) -> Value {
        let answer = self.get(target).await;
        assert_eq!(
            answer.status(),
            StatusCode::OK,
            "{target}: {}",
            text(&answer)
        );
        serde_json::from_slice(answer.body()).unwrap()
    }

    async fn token(&self, pairs: &[(&str, &str)]) -> Answer {
        let answer = self
            .issuer
            .handle(request(Method::POST, "/token", &form(pairs)))
            .await;
        Answer {
            status: answer.status(),
            body: serde_json::from_slice(answer.body()).unwrap_or(Value::Null),
        }
    }

    /// The authorization request, as a client sends a person's browser.
    async fn authorize(
        &self,
        client: &str,
        redirect: &str,
        extra: &[(&str, &str)],
    ) -> Response<Body> {
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(
            b"verifier-verifier-verifier-verifier-verifier",
        ));
        let mut pairs = vec![
            ("response_type", "code"),
            ("client_id", client),
            ("redirect_uri", redirect),
            ("scope", "tunnels"),
            ("state", "client-state"),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
        ];
        pairs.extend_from_slice(extra);
        self.get(&format!("/authorize?{}", form(&pairs))).await
    }

    /// A whole sign-in of `person` for `resource`, up to the client's redirect: the
    /// address the browser ends at.
    async fn sign_in_to(&self, client: &str, redirect: &str, resource: &str, person: u64) -> Url {
        let sent = self
            .authorize(client, redirect, &[("resource", resource)])
            .await;
        let github = location(&sent);
        assert_eq!(github.path(), "/login/oauth/authorize");
        assert_eq!(parameter(&github, "client_id").as_deref(), Some(CLIENT_ID));
        let state = parameter(&github, "state").unwrap();
        let cookie = sent.headers()[header::SET_COOKIE].to_str().unwrap();
        let cookie = cookie.split(';').next().unwrap().to_owned();
        let back = format!(
            "/github/callback?{}",
            form(&[("code", &format!("code-{person}")), ("state", &state)])
        );
        let mut back = request(Method::GET, &back, "");
        back.headers_mut()
            .insert(header::COOKIE, cookie.parse().unwrap());
        location(&self.issuer.handle(back).await)
    }

    async fn exchange(&self, client: &str, redirect: &str, code: &str) -> Answer {
        self.token(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect),
            ("client_id", client),
            (
                "code_verifier",
                "verifier-verifier-verifier-verifier-verifier",
            ),
        ])
        .await
    }

    /// A sign-in with the command line's document, to its tokens.
    async fn sign_in(&self, resource: &str, person: u64) -> Answer {
        let back = self.sign_in_to(CLI, CLI_REDIRECT, resource, person).await;
        let code = parameter(&back, "code").unwrap_or_else(|| panic!("no code: {back}"));
        assert_eq!(parameter(&back, "iss").as_deref(), Some(ISSUER));
        assert_eq!(parameter(&back, "state").as_deref(), Some("client-state"));
        let answer = self.exchange(CLI, CLI_REDIRECT, &code).await;
        assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
        answer
    }

    async fn renew(&self, refresh: &str) -> Answer {
        self.token(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh),
            ("client_id", CLI),
        ])
        .await
    }

    /// The token's claims, once a key the issuer publishes has verified it for
    /// `resource`, as API Gateway's JWT authorizer would.
    async fn verified(&self, token: &str, resource: &str) -> Value {
        let (header, _) = claims(token);
        let keys = self.json("/jwks").await;
        let key = keys["keys"].as_array().unwrap().iter();
        let key = key
            .clone()
            .find(|key| key["kid"] == header["kid"])
            .expect("the token's key");
        let key = DecodingKey::from_rsa_components(
            key["n"].as_str().unwrap(),
            key["e"].as_str().unwrap(),
        );
        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_issuer(&[ISSUER]);
        validation.set_audience(&[resource]);
        let token = jsonwebtoken::decode::<Value>(token, &key.unwrap(), &validation);
        token.expect("a token the published key verifies").claims
    }

    fn change(&self, change: impl FnOnce(&mut World)) {
        change(&mut self.world.lock().unwrap());
    }
}

fn uuid_like() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    format!("{}-{}", std::process::id(), nanos.as_nanos())
}

fn policy() -> Value {
    json!({
        "resources": [
            {"address": A, "organization": "zae-proof", "teams": ["tunnel-a"]},
            {"address": B, "organization": "zae-proof", "teams": ["tunnel-b"]},
            {"address": "https://nobody.example.test", "organization": "zae-proof", "teams": []},
        ],
        "clients": {
            "documents": [CLI, PAGE, "https://clients.example.test/documents/missing.json",
                "https://clients.example.test/documents/other-id.json",
                "https://clients.example.test/documents/foreign-redirect.json",
                "https://clients.example.test/documents/not-json.json"],
            "registered": [{"client_id": "registered-cli", "redirect_uris": ["http://127.0.0.1:1/callback"]}],
        },
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn the_metadata_is_at_both_paths_and_says_what_a_client_needs() {
    let proof = Proof::new(policy()).await;
    let rfc8414 = proof.json("/.well-known/oauth-authorization-server").await;
    let discovery = proof.json("/.well-known/openid-configuration").await;
    println!("metadata: {rfc8414:#}");
    assert_eq!(rfc8414, discovery);
    assert_eq!(
        rfc8414["grant_types_supported"],
        json!(["authorization_code", "refresh_token"])
    );
    assert!(rfc8414.get("device_authorization_endpoint").is_none());
    assert_eq!(rfc8414["issuer"], ISSUER);
    assert_eq!(rfc8414["client_id_metadata_document_supported"], true);
    assert_eq!(rfc8414["code_challenge_methods_supported"], json!(["S256"]));
    assert_eq!(rfc8414["jwks_uri"], format!("{ISSUER}/jwks"));
    assert_eq!(rfc8414["token_endpoint"], format!("{ISSUER}/token"));
    assert_eq!(
        rfc8414["authorization_endpoint"],
        format!("{ISSUER}/authorize")
    );
    assert!(rfc8414.get("registration_endpoint").is_none());
    let keys = proof.json("/jwks").await;
    println!("keys: {keys:#}");
    assert_eq!(keys["keys"][0]["kty"], "RSA");
    assert!(keys["keys"][0].get("d").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_signs_in_with_a_fetched_document_and_renews_with_no_secret() {
    let proof = Proof::new(policy()).await;
    let first = proof.sign_in(A, ALICE).await;
    let (header, _) = claims(first.access());
    let seen = proof.verified(first.access(), A).await;
    println!("header: {header}\nclaims: {seen:#}");
    assert_eq!(header["alg"], "RS256");
    assert_eq!(header["typ"], "at+jwt");
    assert_eq!(seen["iss"], ISSUER);
    assert_eq!(seen["aud"], A);
    assert_eq!(seen["sub"], "github:1001");
    assert_eq!(seen["client_id"], CLI);
    assert_eq!(seen["scope"], "tunnels");
    assert_eq!(proof.world.lock().unwrap().fetched["cli.json"], 1);
    // GitHub took the App's proof, which KMS signed.
    assert_eq!(proof.world.lock().unwrap().proofs, 1);

    let renewed = proof.renew(&first.refresh()).await;
    assert_eq!(renewed.status, StatusCode::OK, "{}", renewed.body);
    let again = proof.verified(renewed.access(), A).await;
    assert_eq!(again["sub"], "github:1001");
    assert_eq!(again["aud"], A);
    assert_ne!(renewed.refresh(), first.refresh());

    // A second sign-in names the same person.
    let second = proof.sign_in(A, ALICE).await;
    assert_eq!(
        proof.verified(second.access(), A).await["sub"],
        "github:1001"
    );

    // The page, with its own document and its exact redirect.
    let back = proof.sign_in_to(PAGE, PAGE_REDIRECT, A, ALICE).await;
    let code = parameter(&back, "code").unwrap();
    let page = proof.exchange(PAGE, PAGE_REDIRECT, &code).await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    assert_eq!(proof.verified(page.access(), A).await["client_id"], PAGE);

    // A client id registered beforehand.
    let back = proof
        .sign_in_to("registered-cli", CLI_REDIRECT, A, ALICE)
        .await;
    let code = parameter(&back, "code").unwrap();
    let registered = proof.exchange("registered-cli", CLI_REDIRECT, &code).await;
    assert_eq!(registered.status, StatusCode::OK, "{}", registered.body);

    // A token for one broker is not one for the other.
    let (_, raw) = claims(first.access());
    assert_ne!(raw["aud"], B);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_whose_document_is_not_taken_gets_nowhere() {
    let proof = Proof::new(policy()).await;
    proof.change(|world| {
        let base = "https://clients.example.test/documents/";
        let other = document(
            "https://elsewhere.example.test/id.json",
            "http://127.0.0.1:1/callback",
        );
        world.documents.insert("other-id.json".to_owned(), other);
        let foreign = document(
            &format!("{base}foreign-redirect.json"),
            "https://evil.example.test/cb",
        );
        world
            .documents
            .insert("foreign-redirect.json".to_owned(), foreign);
        let (_, _, body) = document(
            &format!("{base}not-json.json"),
            "http://127.0.0.1:1/callback",
        );
        world.documents.insert(
            "not-json.json".to_owned(),
            (200, "text/html".to_owned(), body),
        );
    });
    for (client, redirect) in [
        // Not on the operator's list, though the stand-in would serve it.
        (
            "https://clients.example.test/documents/unlisted.json",
            CLI_REDIRECT,
        ),
        (
            "https://clients.example.test/documents/missing.json",
            CLI_REDIRECT,
        ),
        (
            "https://clients.example.test/documents/other-id.json",
            CLI_REDIRECT,
        ),
        (
            "https://clients.example.test/documents/foreign-redirect.json",
            "https://evil.example.test/cb",
        ),
        (
            "https://clients.example.test/documents/not-json.json",
            CLI_REDIRECT,
        ),
        // No document and no registration.
        ("some-client", CLI_REDIRECT),
    ] {
        let answer = proof.authorize(client, redirect, &[("resource", A)]).await;
        println!("{client}: {} {}", answer.status(), text(&answer).trim());
        assert_eq!(answer.status(), StatusCode::BAD_REQUEST);
        assert!(answer.headers().get(header::LOCATION).is_none());
    }
    assert!(
        !proof
            .world
            .lock()
            .unwrap()
            .fetched
            .contains_key("unlisted.json")
    );
    // A redirect the document does not list, for a client that is taken.
    let answer = proof
        .authorize(CLI, "http://127.0.0.1:53999/elsewhere", &[("resource", A)])
        .await;
    assert_eq!(
        answer.status(),
        StatusCode::BAD_REQUEST,
        "{}",
        text(&answer)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn who_is_not_in_the_team_gets_no_token() {
    let proof = Proof::new(policy()).await;
    // In the organisation and not in the team, and in the other broker's team.
    for (person, resource) in [
        (BOB, A),
        (CAROL, A),
        (ALICE, B),
        (ALICE, "https://nobody.example.test"),
    ] {
        let back = proof.sign_in_to(CLI, CLI_REDIRECT, resource, person).await;
        println!("{person} at {resource}: {back}");
        assert_eq!(parameter(&back, "error").as_deref(), Some("access_denied"));
        assert!(parameter(&back, "code").is_none());
        assert!(
            parameter(&back, "error_description")
                .unwrap()
                .contains("is not admitted")
        );
        assert_eq!(parameter(&back, "iss").as_deref(), Some(ISSUER));
    }
    // An address the issuer was not told of, and no address at all.
    for extra in [&[("resource", "https://other.example.test")][..], &[][..]] {
        let back = location(&proof.authorize(CLI, CLI_REDIRECT, extra).await);
        println!("{extra:?}: {back}");
        assert_eq!(parameter(&back, "error").as_deref(), Some("invalid_target"));
    }
    // No challenge.
    let pairs = [
        ("response_type", "code"),
        ("client_id", CLI),
        ("redirect_uri", CLI_REDIRECT),
        ("scope", "tunnels"),
        ("resource", A),
    ];
    let back = location(&proof.get(&format!("/authorize?{}", form(&pairs))).await);
    assert_eq!(
        parameter(&back, "error").as_deref(),
        Some("invalid_request"),
        "{back}"
    );
    // A sign-in that comes back in a browser that did not begin it.
    let sent = proof.authorize(CLI, CLI_REDIRECT, &[("resource", A)]).await;
    let state = parameter(&location(&sent), "state").unwrap();
    let back = format!(
        "/github/callback?{}",
        form(&[("code", "code-1001"), ("state", &state)])
    );
    let answer = proof.get(&back).await;
    assert_eq!(
        answer.status(),
        StatusCode::BAD_REQUEST,
        "{}",
        text(&answer)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_member_is_refused_at_the_next_renewal_and_signs_in_again_as_the_same_owner() {
    let proof = Proof::new(policy()).await;
    let tokens = proof.sign_in(A, ALICE).await;
    proof.change(|world| {
        world.teams.get_mut(&TEAM_A).unwrap().members.remove(&ALICE);
    });
    let refused = proof.renew(&tokens.refresh()).await;
    println!("removed: {} {}", refused.status, refused.body);
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    assert_eq!(refused.error(), "invalid_grant");
    // Put back, the old sign-in stays ended, and a new one names the same person.
    proof.change(|world| {
        world.teams.get_mut(&TEAM_A).unwrap().members.insert(ALICE);
    });
    assert_eq!(
        proof.renew(&tokens.refresh()).await.error(),
        "invalid_grant"
    );
    let again = proof.sign_in(A, ALICE).await;
    assert_eq!(
        proof.verified(again.access(), A).await["sub"],
        "github:1001"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_retry_within_the_window_asks_github_again_and_a_removed_member_gets_nothing() {
    let proof = Proof::new(policy()).await;
    let tokens = proof.sign_in(A, ALICE).await;
    let renewed = proof.renew(&tokens.refresh()).await;
    assert_eq!(renewed.status, StatusCode::OK, "{}", renewed.body);
    // A retry of the spent token while still a member: the stored answer.
    let retried = proof.renew(&tokens.refresh()).await;
    assert_eq!(retried.status, StatusCode::OK, "{}", retried.body);
    assert_eq!(retried.access(), renewed.access());
    // Removed: neither the spent token nor its successor brings anything back.
    proof.change(|world| {
        world.teams.get_mut(&TEAM_A).unwrap().members.remove(&ALICE);
    });
    let spent = proof.renew(&tokens.refresh()).await;
    println!(
        "the spent token, after removal: {} {}",
        spent.status, spent.body
    );
    assert_eq!(spent.error(), "invalid_grant");
    let next = proof.renew(&renewed.refresh()).await;
    assert_eq!(next.error(), "invalid_grant");
    // And GitHub unreachable: the retry waits, and nothing is spent.
    proof.change(|world| {
        world.teams.get_mut(&TEAM_A).unwrap().members.insert(ALICE);
    });
    let again = proof.sign_in(A, ALICE).await;
    let renewed = proof.renew(&again.refresh()).await;
    proof.change(|world| world.down = true);
    let waiting = proof.renew(&again.refresh()).await;
    assert_eq!(waiting.error(), "temporarily_unavailable");
    proof.change(|world| world.down = false);
    let retried = proof.renew(&again.refresh()).await;
    assert_eq!(retried.access(), renewed.access());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_renewal_while_github_cannot_be_asked_spends_nothing() {
    let proof = Proof::new(policy()).await;
    let tokens = proof.sign_in(A, ALICE).await;
    proof.change(|world| world.down = true);
    let waiting = proof.renew(&tokens.refresh()).await;
    println!("GitHub down: {} {}", waiting.status, waiting.body);
    assert_eq!(waiting.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(waiting.error(), "temporarily_unavailable");
    // A sign-in meanwhile is sent back with the same word, and no code.
    let back = proof.sign_in_to(CLI, CLI_REDIRECT, A, ALICE).await;
    assert_eq!(
        parameter(&back, "error").as_deref(),
        Some("temporarily_unavailable")
    );
    proof.change(|world| world.down = false);
    let renewed = proof.renew(&tokens.refresh()).await;
    assert_eq!(renewed.status, StatusCode::OK, "{}", renewed.body);
    assert_ne!(renewed.refresh(), tokens.refresh(), "a new refresh token");
    // Within the library's retry window, the new refresh token is answered with the
    // stored answer that made it: the same two tokens, and nothing new is signed.
    // `oauth-as` 1.2.0 sets the stored answer on the next record as well as on the
    // spent one (src/server.rs, lines 6617 to 6619).
    let coalesced = proof.renew(&renewed.refresh()).await;
    assert_eq!(coalesced.status, StatusCode::OK, "{}", coalesced.body);
    assert_eq!(coalesced.refresh(), renewed.refresh());
    assert_eq!(coalesced.access(), renewed.access());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_renewal_while_the_key_cannot_sign_is_tried_again_with_the_same_token() {
    let proof = Proof::new(policy()).await;
    let tokens = proof.sign_in(A, ALICE).await;
    let kms = aws_sdk_kms::Client::new(&proof.emulator.config);
    kms.disable_key()
        .key_id(&proof.token_key)
        .send()
        .await
        .unwrap();
    let failed = proof.renew(&tokens.refresh()).await;
    println!("key disabled: {} {}", failed.status, failed.body);
    assert_eq!(failed.status, StatusCode::INTERNAL_SERVER_ERROR);
    kms.enable_key()
        .key_id(&proof.token_key)
        .send()
        .await
        .unwrap();
    let renewed = proof.renew(&tokens.refresh()).await;
    println!("key enabled: {} {}", renewed.status, renewed.error());
    assert_eq!(renewed.status, StatusCode::OK, "{}", renewed.body);
    // The token that was renewed is spent now: presented again later, it ends the sign-in.
    let next = proof.renew(&renewed.refresh()).await;
    assert_eq!(next.status, StatusCode::OK, "{}", next.body);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rename_keeps_a_person_and_a_team_and_an_old_slug_admits_nobody_new() {
    let proof = Proof::new(policy()).await;
    let tokens = proof.sign_in(A, ALICE).await;
    // The person changes their login.
    proof.change(|world| {
        world.people.insert(ALICE, "alice-renamed".to_owned());
    });
    let renewed = proof.renew(&tokens.refresh()).await;
    assert_eq!(renewed.status, StatusCode::OK, "{}", renewed.body);
    assert_eq!(
        proof.verified(renewed.access(), A).await["sub"],
        "github:1001"
    );
    // The team is renamed, and its old slug goes to another team, which Carol is in.
    proof.change(|world| {
        world.teams.get_mut(&TEAM_A).unwrap().slug = "tunnel-a-renamed".to_owned();
        let taken = Team {
            slug: "tunnel-a".to_owned(),
            members: HashSet::from([CAROL]),
        };
        world.teams.insert(903, taken);
    });
    let renewed = proof.renew(&renewed.refresh()).await;
    assert_eq!(renewed.status, StatusCode::OK, "{}", renewed.body);
    let back = proof.sign_in_to(CLI, CLI_REDIRECT, A, CAROL).await;
    println!("the old slug's new team: {back}");
    assert_eq!(parameter(&back, "error").as_deref(), Some("access_denied"));
    // The team is deleted: everybody is refused.
    proof.change(|world| {
        world.teams.remove(&TEAM_A);
    });
    let refused = proof.renew(&renewed.refresh()).await;
    assert_eq!(refused.error(), "invalid_grant", "{}", refused.body);
    let back = proof.sign_in_to(CLI, CLI_REDIRECT, A, ALICE).await;
    assert_eq!(parameter(&back, "error").as_deref(), Some("access_denied"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_ends_when_its_time_is_over_and_a_revoked_one_at_once() {
    let mut short = policy();
    short["sign_in_seconds"] = json!(2);
    let proof = Proof::new(short).await;
    let tokens = proof.sign_in(A, ALICE).await;
    let renewed = proof.renew(&tokens.refresh()).await;
    assert_eq!(renewed.status, StatusCode::OK, "{}", renewed.body);
    tokio::time::sleep(Duration::from_secs(3)).await;
    let ended = proof.renew(&renewed.refresh()).await;
    println!("after the window: {} {}", ended.status, ended.body);
    assert_eq!(ended.error(), "invalid_grant");

    // Signing out: the refresh token is revoked with no secret.
    let tokens = proof.sign_in(A, ALICE).await;
    let revoke = form(&[("token", &tokens.refresh()), ("client_id", CLI)]);
    let revoked = proof
        .issuer
        .handle(request(Method::POST, "/revoke", &revoke))
        .await;
    assert_eq!(revoked.status(), StatusCode::OK, "{}", text(&revoked));
    assert_eq!(
        proof.renew(&tokens.refresh()).await.error(),
        "invalid_grant"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_key_that_is_replaced_stays_published() {
    let emulator = Emulator::start();
    let (old, _) = emulator.key().await;
    let (new, _) = emulator.key().await;
    let proof = Proof::with(emulator, policy(), Some(vec![new.clone(), old.clone()])).await;
    let keys = proof.json("/jwks").await;
    let kids: Vec<&str> = keys["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|key| key["kid"].as_str().unwrap())
        .collect();
    println!("published: {kids:?}");
    assert_eq!(kids, [new.as_str(), old.as_str()]);
    let tokens = proof.sign_in(A, ALICE).await;
    assert_eq!(claims(tokens.access()).0["kid"], new.as_str());
}
