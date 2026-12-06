//! What a call takes when AWS does not answer. Nothing is on the network here.

mod alone;
#[allow(dead_code)]
mod faults;
mod gateway;

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use aws_smithy_runtime_api::{
    client::{
        http::{HttpConnector, HttpConnectorFuture},
        orchestrator::{HttpRequest, HttpResponse},
    },
    http::StatusCode,
};
use aws_smithy_types::body::SdkBody;
use base64::{Engine, prelude::BASE64_STANDARD};
use p256::{
    ecdsa::{DerSignature, SigningKey, signature::Signer},
    pkcs8::EncodePublicKey,
};
use serde_json::{Value, json};
use tokio::time::Instant;

/// The Lambda has 28 seconds, and API Gateway gives it 30.
#[tokio::test(start_paused = true)]
async fn a_call_that_aws_does_not_answer_is_answered_before_the_lambda_stops() {
    let alone = || alone::broker(gateway::sign_in());
    let pages = alone::broker_with(gateway::sign_in(), EndlessPages::default());
    let target = r#"{"tunnel":"home","service":"web"}"#;
    for (broker, method, path, body) in [
        (alone(), "GET", "/tunnels", ""),
        (alone(), "POST", "/tunnels", r#"{"name":"home"}"#),
        (alone(), "GET", "/.well-known/jwks.json", ""),
        (alone(), "POST", "/check", target),
        (alone(), "POST", "/sessions", &session_request().to_string()),
        (
            alone(),
            "POST",
            "/grants",
            r#"{"session":"one","service":"web"}"#,
        ),
        (alone(), "POST", "/resume", r#"{"session":"one"}"#),
        (alone(), "POST", "/terminate", r#"{"session":"one"}"#),
        (pages, "GET", "/tunnels", ""),
    ] {
        let event = gateway::event("a-person", method, path, body);
        let request = lambda_http::request::from_str(&event.to_string()).unwrap();
        let asked = Instant::now();

        let answer = broker.handle(request).await;

        let took = asked.elapsed();
        assert!(took <= Duration::from_secs(27), "{method} {took:?}");
        assert_eq!(answer.status(), 503);
        let body: Value = serde_json::from_slice(answer.body()).unwrap();
        assert_eq!(body["error"], "unavailable");
    }
}

/// However slow the calls before it are.
#[tokio::test(start_paused = true)]
async fn a_name_that_comes_to_nothing_is_freed_before_the_call_is_stopped() {
    let slow = Slow::default();
    let calls = Arc::clone(&slow.0);
    let broker = alone::broker_with(gateway::sign_in(), slow);
    let event = gateway::event("a-person", "POST", "/tunnels", r#"{"name":"home"}"#);
    let request = lambda_http::request::from_str(&event.to_string()).unwrap();

    let answer = broker.handle(request).await;

    assert_eq!(answer.status(), 503);
    let calls = calls.lock().unwrap();
    // The first try of each was lost and the second went through.
    for call in [
        "UpdateItem ADD",
        "PutItem",
        "CreateActivation",
        "DeleteItem",
        "DeleteActivation",
        "UpdateItem DELETE",
    ] {
        assert_eq!(calls.get(call), Some(&2), "{calls:?}");
    }
}

fn session_request() -> Value {
    json!({
        "tunnel": "home",
        "service": "web",
        "client_key": {
            "kty": "OKP",
            "crv": "X25519",
            "x": "hSDwCYkwp1R0i33ctD73Wg2_Og0mOBr066SpjqqbTmo",
        },
        "protocols": ["Noise_IK_25519_ChaChaPoly_SHA256"],
    })
}

/// However slow the calls before it are, and the one that should have recorded it.
#[tokio::test(start_paused = true)]
async fn a_session_that_is_not_recorded_is_ended_before_the_call_is_stopped() {
    let slow = SlowStart::default();
    let calls = Arc::clone(&slow.0);
    let broker = alone::broker_with(gateway::sign_in(), slow);
    let body = session_request().to_string();
    let event = gateway::event("a-person", "POST", "/sessions", &body);
    let request = lambda_http::request::from_str(&event.to_string()).unwrap();
    let asked = Instant::now();

    let answer = broker.handle(request).await;

    assert_eq!(answer.status(), 503);
    let took = asked.elapsed();
    assert!(took <= Duration::from_secs(27), "{took:?}");
    let calls = calls.lock().unwrap();
    assert_eq!(calls.get("StartSession"), Some(&1), "{calls:?}");
    assert_eq!(calls.get("TerminateSession"), Some(&2), "{calls:?}");
}

/// Gets a code where AWS has a backlog, and returns the time it took.
async fn register_with(backlog: &Backlog) -> Duration {
    let broker = alone::broker_with(gateway::sign_in(), backlog.clone());
    let event = gateway::event("a-person", "POST", "/tunnels", r#"{"name":"home"}"#);
    let request = lambda_http::request::from_str(&event.to_string()).unwrap();
    let asked = Instant::now();
    let answer = broker.handle(request).await;
    assert_eq!(answer.status(), 201, "{answer:?}");
    asked.elapsed()
}

#[tokio::test(start_paused = true)]
async fn a_backlog_of_expired_activations_makes_no_registration_slow() {
    for backlog in [
        Backlog::new([expired("1")], Duration::ZERO, Duration::ZERO),
        Backlog::new([expired("1")], Duration::ZERO, Duration::from_millis(300)),
        Backlog::new([expired("1")], Duration::from_millis(700), Duration::ZERO),
        // None to delete, and always one page more.
        Backlog::new([], Duration::from_millis(100), Duration::ZERO),
        Backlog::new([expired("1")], Duration::from_hours(1), Duration::ZERO),
        Backlog::new([expired("1")], Duration::ZERO, Duration::from_hours(1)),
    ] {
        let took = register_with(&backlog).await;

        assert!(took <= Duration::from_millis(2100), "{took:?} {backlog:?}");
        let deleted = backlog.deleted.lock().unwrap().len();
        assert!(deleted <= 20, "{deleted} {backlog:?}");
    }
}

/// Those that AWS does not delete are listed first, and at each registration.
#[tokio::test(start_paused = true)]
async fn activations_that_are_not_deleted_do_not_keep_the_rest_from_being() {
    for kind in ["stuck", "refused"] {
        let mut page: Vec<_> = (0..25).map(|n| expired(&format!("{kind}-{n}"))).collect();
        page.extend([expired("one"), expired("two")]);
        let mut backlog = Backlog::new([], Duration::ZERO, Duration::ZERO);
        backlog.page = Value::Array(page);
        backlog.others = Some(json!([]));
        let took = register_with(&backlog).await;

        assert!(took <= Duration::from_millis(2100), "{took:?} {kind}");
        let mut deleted = backlog.deleted.lock().unwrap().clone();
        deleted.sort();
        assert_eq!(deleted, ["one", "two"], "{kind}");
    }
}

/// The node role's name changes with the format of names.
#[tokio::test(start_paused = true)]
async fn activations_of_an_earlier_node_role_are_deleted_too() {
    let mut backlog = Backlog::new([expired("new-role")], Duration::ZERO, Duration::ZERO);
    let mut old = expired("old-role");
    old["IamRole"] = json!("another-role");
    let mut another = expired("another");
    another["Tags"] = json!([{"Key": "zae-tunnel-deployment", "Value": "another"}]);
    backlog.others = Some(json!([another, old]));
    register_with(&backlog).await;

    let mut deleted = backlog.deleted.lock().unwrap().clone();
    deleted.sort();
    assert_eq!(deleted, ["new-role", "old-role"]);
}

/// The emulator makes none of the rest, so this is what AWS may answer.
#[tokio::test(start_paused = true)]
async fn only_what_aws_says_ran_out_and_is_the_deployments_is_deleted() {
    let changed = |id: &str, member: &str, value: Value| {
        let mut activation = expired(id);
        activation[member] = value;
        activation
    };
    let tag = |key: &str, value: &str| json!([{"Key": key, "Value": value}]);
    let backlog = Backlog::new(
        [
            changed("not-expired", "Expired", json!(false)),
            changed("not-said", "Expired", Value::Null),
            changed("to-come", "ExpirationDate", json!(now() + 60)),
            changed("never", "ExpirationDate", Value::Null),
            changed("untagged", "Tags", Value::Null),
            changed("another", "Tags", tag("zae-tunnel-deployment", "another")),
            changed("not-the-tag", "Tags", tag("deployment", "test")),
            changed("no-id", "ActivationId", Value::Null),
            // As AWS writes a role, and one that was used.
            changed("used", "RegistrationsCount", json!(1)),
            changed("role", "IamRole", json!("service-role/a-role")),
        ],
        Duration::ZERO,
        Duration::ZERO,
    );
    register_with(&backlog).await;

    let mut deleted = backlog.deleted.lock().unwrap().clone();
    deleted.sort();
    deleted.dedup();
    assert_eq!(deleted, ["role", "used"]);
    // Of the node role first, so that another's are not read while there is a backlog.
    let asked = backlog.asked.lock().unwrap().clone();
    let filter = json!([{"FilterKey": "IamRole", "FilterValues": ["a-role"]}]);
    assert!(!asked.is_empty());
    assert!(
        asked.iter().all(|asked| asked["Filters"] == filter),
        "{asked:?}"
    );
}

fn now() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    now.as_secs()
}

/// An activation of this deployment that ran out, as AWS lists it.
fn expired(id: &str) -> Value {
    json!({
        "ActivationId": id,
        "IamRole": "a-role",
        "RegistrationLimit": 1,
        "RegistrationsCount": 0,
        "ExpirationDate": now() - 60,
        "Expired": true,
        "Tags": [
            {"Key": "zae-tunnel-deployment", "Value": "test"},
            {"Key": "zae-tunnel-tunnel", "Value": "home"},
        ],
    })
}

/// AWS, with pages of activations that do not end. It lists and deletes each in a time
/// of its own, and does the rest at once. One whose id says so it does not delete.
#[derive(Clone, Debug)]
struct Backlog {
    page: Value,
    /// What is listed with no filter. With it, each list is one page.
    others: Option<Value>,
    lists: Duration,
    deletes: Duration,
    asked: Arc<Mutex<Vec<Value>>>,
    deleted: Arc<Mutex<Vec<String>>>,
}

impl Backlog {
    fn new<const N: usize>(page: [Value; N], lists: Duration, deletes: Duration) -> Backlog {
        Backlog {
            page: Value::Array(page.into()),
            others: None,
            lists,
            deletes,
            asked: Arc::default(),
            deleted: Arc::default(),
        }
    }
}

impl HttpConnector for Backlog {
    fn call(&self, request: HttpRequest) -> HttpConnectorFuture {
        let call = faults::name(&request);
        let asked: Value = serde_json::from_slice(request.body().bytes().unwrap()).unwrap();
        let aws = self.clone();
        HttpConnectorFuture::new(async move {
            let body = match &*call {
                "DescribeActivations" => {
                    let filtered = asked["Filters"].is_array();
                    let page = {
                        let mut pages = aws.asked.lock().unwrap();
                        pages.push(asked);
                        pages.len().to_string()
                    };
                    tokio::time::sleep(aws.lists).await;
                    match aws.others {
                        Some(others) if !filtered => json!({"ActivationList": others}),
                        Some(_) => json!({"ActivationList": aws.page}),
                        None => json!({"ActivationList": aws.page, "NextToken": page}),
                    }
                }
                "DeleteActivation" => {
                    tokio::time::sleep(aws.deletes).await;
                    let id = asked["ActivationId"].as_str().unwrap().to_owned();
                    if id.starts_with("stuck") {
                        return std::future::pending().await;
                    }
                    if id.starts_with("refused") {
                        let body = json!({"__type": "TooManyUpdates"}).to_string();
                        let status = StatusCode::try_from(400).unwrap();
                        return Ok(HttpResponse::new(status, SdkBody::from(body)));
                    }
                    aws.deleted.lock().unwrap().push(id);
                    json!({})
                }
                "CreateActivation" => {
                    json!({"ActivationId": "an-activation", "ActivationCode": "its-code"})
                }
                _ => json!({}),
            };
            let status = StatusCode::try_from(200).unwrap();
            Ok(HttpResponse::new(status, SdkBody::from(body.to_string())))
        })
    }
}

/// AWS, where each call takes a second try, and the record is never completed. It
/// counts the calls it has done or lost, by name.
#[derive(Debug, Default)]
struct Slow(Arc<Mutex<HashMap<String, u32>>>);

impl HttpConnector for Slow {
    fn call(&self, request: HttpRequest) -> HttpConnectorFuture {
        let call = faults::name(&request);
        let calls = Arc::clone(&self.0);
        HttpConnectorFuture::new(async move {
            if call == "UpdateItem SET" {
                return std::future::pending().await;
            }
            let tries = calls.lock().unwrap().get(&call).copied().unwrap_or(0);
            let (time, status) = if tries == 0 { (2900, 500) } else { (1800, 200) };
            tokio::time::sleep(Duration::from_millis(time)).await;
            *calls.lock().unwrap().entry(call).or_default() += 1;
            let body = json!({"ActivationId": "an-activation", "ActivationCode": "its-code"});
            let status = StatusCode::try_from(status).unwrap();
            Ok(HttpResponse::new(status, SdkBody::from(body.to_string())))
        })
    }
}

/// DynamoDB, with a query that has always one page more.
#[derive(Debug, Default)]
struct EndlessPages(AtomicU64);

impl HttpConnector for EndlessPages {
    fn call(&self, _: HttpRequest) -> HttpConnectorFuture {
        let page = self.0.fetch_add(1, Ordering::SeqCst).to_string();
        HttpConnectorFuture::new(async move {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let next = json!({"pk": {"S": "owner"}, "sk": {"S": page}});
            let body = json!({"Items": [], "Count": 0, "LastEvaluatedKey": next});
            let status = StatusCode::try_from(200).unwrap();
            Ok(HttpResponse::new(status, SdkBody::from(body.to_string())))
        })
    }
}

/// AWS with one tunnel, where each call takes a second try but the start of a session,
/// which takes as long in one, and the record is never completed. It counts the calls it
/// has done or lost, by name.
#[derive(Debug, Default)]
struct SlowStart(Arc<Mutex<HashMap<String, u32>>>);

impl HttpConnector for SlowStart {
    fn call(&self, request: HttpRequest) -> HttpConnectorFuture {
        let call = faults::name(&request);
        let calls = Arc::clone(&self.0);
        HttpConnectorFuture::new(async move {
            if call == "UpdateItem SET" {
                return std::future::pending().await;
            }
            let tries = calls.lock().unwrap().get(&call).copied().unwrap_or(0);
            let (time, status) = match (&*call, tries) {
                ("StartSession", _) => (4900, 200),
                (_, 0) => (2900, 500),
                _ => (1800, 200),
            };
            tokio::time::sleep(Duration::from_millis(time)).await;
            *calls.lock().unwrap().entry(call.clone()).or_default() += 1;
            let body = match &*call {
                "Query" => json!({"Count": 1, "Items": [tunnel_item()]}),
                "GetPublicKey" => json!({"PublicKey": BASE64_STANDARD.encode(public_key())}),
                "Sign" => json!({"Signature": BASE64_STANDARD.encode(signature())}),
                "StartSession" => json!({
                    "SessionId": "a-session",
                    "StreamUrl": "wss://aws.example/a-session",
                    "TokenValue": "a-token",
                }),
                _ => json!({}),
            };
            let status = StatusCode::try_from(status).unwrap();
            Ok(HttpResponse::new(status, SdkBody::from(body.to_string())))
        })
    }
}

/// A tunnel that can be started, as DynamoDB has it.
fn tunnel_item() -> Value {
    let key = json!({"M": {
        "kty": {"S": "OKP"},
        "crv": {"S": "X25519"},
        "x": {"S": "3p7bfXt9wbTTW2HC7OQ1Nz-DQ8hbeGdNrfx-FG-IK08"},
    }});
    let service = json!({"M": {
        "name": {"S": "web"},
        "host": {"S": "127.0.0.1"},
        "port": {"N": "8080"},
    }});
    json!({
        "pk": {"S": "owner#user:a-person"},
        "sk": {"S": "tunnel#home"},
        "id": {"S": "a-tunnel"},
        "name": {"S": "home"},
        "code_expires": {"N": "1796273671"},
        "kept": {"S": "mi-0123456789abcdef0"},
        "services": {"L": [service]},
        "public_key": key,
        "protocols": {"L": [{"S": "Noise_IK_25519_ChaChaPoly_SHA256"}]},
    })
}

/// The public half of a key, as KMS has it (RFC 5480).
fn public_key() -> Vec<u8> {
    let key = SigningKey::from_slice(&[7; 32]).unwrap();
    let der = key.verifying_key().to_public_key_der().unwrap();
    der.into_vec()
}

fn signature() -> Vec<u8> {
    let key = SigningKey::from_slice(&[7; 32]).unwrap();
    let signature: DerSignature = key.sign(b"anything");
    signature.as_bytes().to_vec()
}
