//! The program, run as a process of its own against a stand-in for the API that
//! Lambda gives a function.

use std::{
    process::{Child, Command, Output, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Router,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::{Value, json};
use tokio::{net::TcpListener, sync::mpsc, time::timeout};

const PROGRAM: &str = env!("CARGO_BIN_EXE_zae-tunnel-broker");

/// The settings the construct gives the Lambda.
const SETTINGS: [(&str, &str); 20] = [
    ("ZAE_TUNNEL_BUILD", "the-build"),
    ("ZAE_TUNNEL_ISSUER", "https://pool.example/us-east-1_Pool"),
    ("ZAE_TUNNEL_SIGN_IN_ADDRESS", "https://sign-in.example"),
    ("ZAE_TUNNEL_CLIENT_ID", "the-client"),
    (
        "ZAE_TUNNEL_ADDRESSES",
        "https://abcde12345.execute-api.us-east-1.amazonaws.com https://broker.example",
    ),
    ("ZAE_TUNNEL_SCOPE", "broker"),
    (
        "ZAE_TUNNEL_SIGNED_OUT",
        "http://127.0.0.1:21894/signed-out http://127.0.0.1:26631/signed-out",
    ),
    ("ZAE_TUNNEL_DEPLOYMENT", "test"),
    ("ZAE_TUNNEL_TABLE", "zae-tunnel-test"),
    ("ZAE_TUNNEL_NODE_ROLE", "zae-tunnel-test-node"),
    (
        "ZAE_TUNNEL_NODE_IDENTITY",
        "arn:aws:sts::111122223333:assumed-role/zae-tunnel-test-node/",
    ),
    ("ZAE_TUNNEL_LOWEST_AGENT_VERSION", "0.1.0"),
    ("ZAE_TUNNEL_CODE_MINUTES", "10"),
    ("ZAE_TUNNEL_CODE_LIMIT", "10"),
    ("ZAE_TUNNEL_GRANT_KEYS", "a-key another-key"),
    ("ZAE_TUNNEL_DOCUMENT", "zae-tunnel-test-port"),
    ("ZAE_TUNNEL_GRANT_MINUTES", "60"),
    ("ZAE_TUNNEL_LIVE_SESSION_LIMIT", "10"),
    ("ZAE_TUNNEL_START_LIMIT", "200"),
    ("ZAE_TUNNEL_DEPLOYMENT_START_LIMIT", "1000"),
];

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

type Answers = mpsc::UnboundedSender<Value>;

/// Hands out the one event, and then keeps the function waiting.
async fn next(State((event, _)): State<(Arc<Mutex<Option<Value>>>, Answers)>) -> Response {
    let event = event.lock().unwrap().take();
    match event {
        Some(event) => {
            let headers = [
                ("lambda-runtime-aws-request-id", "one"),
                ("lambda-runtime-deadline-ms", "4102444800000"),
                (
                    "lambda-runtime-invoked-function-arn",
                    "arn:aws:lambda:us-east-1:111122223333:function:broker",
                ),
            ];
            (headers, event.to_string()).into_response()
        }
        None => std::future::pending().await,
    }
}

async fn answer(
    State((_, answers)): State<(Arc<Mutex<Option<Value>>>, Answers)>,
    answer: String,
) -> StatusCode {
    answers
        .send(serde_json::from_str(&answer).unwrap())
        .unwrap();
    StatusCode::ACCEPTED
}

/// A function's program gets its address and its limits from Lambda this way.
fn lambda(program: &mut Command, api: &str) {
    program
        // None of this process's own, so no credentials that are real.
        .env_clear()
        .env("AWS_REGION", "us-east-1")
        .env("AWS_ACCESS_KEY_ID", "made-up")
        .env("AWS_SECRET_ACCESS_KEY", "made-up")
        .env("AWS_SESSION_TOKEN", "made-up")
        .env("AWS_LAMBDA_RUNTIME_API", api)
        .env("AWS_LAMBDA_FUNCTION_NAME", "broker")
        .env("AWS_LAMBDA_FUNCTION_MEMORY_SIZE", "128")
        .env("AWS_LAMBDA_FUNCTION_VERSION", "$LATEST")
        .env("AWS_LAMBDA_LOG_STREAM_NAME", "stream")
        .env("AWS_LAMBDA_LOG_GROUP_NAME", "group");
    // Windows opens no socket without it.
    if let Some(root) = std::env::var_os("SystemRoot") {
        program.env("SystemRoot", root);
    }
}

/// The settings the construct gives the Lambda of a broker at an issuer outside the
/// deployment, which has no user pool: its own pool's are left out.
fn outside() -> Vec<(&'static str, &'static str)> {
    let pool = [
        "ZAE_TUNNEL_ISSUER",
        "ZAE_TUNNEL_SIGN_IN_ADDRESS",
        "ZAE_TUNNEL_CLIENT_ID",
        "ZAE_TUNNEL_SIGNED_OUT",
        "ZAE_TUNNEL_SCOPE",
    ];
    let mut settings: Vec<_> = SETTINGS
        .into_iter()
        .filter(|(name, _)| !pool.contains(name))
        .collect();
    settings.extend([
        ("ZAE_TUNNEL_ISSUER_AT", "https://issuer.example/tenant"),
        ("ZAE_TUNNEL_SCOPE", "tunnels"),
        ("ZAE_TUNNEL_OTHER_SCOPES", "offline_access email"),
    ]);
    settings
}

/// Runs the program with the event and returns what it answers.
async fn invoke(event: Value) -> Value {
    invoke_with(event, SETTINGS.to_vec()).await
}

/// The same, with these settings.
async fn invoke_with(event: Value, settings: Vec<(&str, &str)>) -> Value {
    let (answers, mut answered) = mpsc::unbounded_channel();
    let api = Router::new()
        .route("/2018-06-01/runtime/invocation/next", get(next))
        .route("/2018-06-01/runtime/invocation/one/response", post(answer))
        .with_state((Arc::new(Mutex::new(Some(event))), answers));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    tokio::spawn(async { axum::serve(listener, api).await });

    let mut program = Command::new(PROGRAM);
    lambda(&mut program, &address);
    program.envs(settings);
    let _running = Running(program.spawn().unwrap());
    let answer = timeout(Duration::from_secs(30), answered.recv()).await;
    answer.expect("the program answered nothing").unwrap()
}

/// An event as API Gateway's HTTP API sends it, in the format 2.0.
fn event(method: &str, path: &str) -> Value {
    json!({
        "version": "2.0",
        "routeKey": "$default",
        "rawPath": path,
        "rawQueryString": "",
        "headers": {
            "accept": "*/*",
            "host": "abcde12345.execute-api.us-east-1.amazonaws.com",
            "x-forwarded-proto": "https",
        },
        "requestContext": {
            "accountId": "111122223333",
            "apiId": "abcde12345",
            "domainName": "abcde12345.execute-api.us-east-1.amazonaws.com",
            "domainPrefix": "abcde12345",
            "http": {
                "method": method,
                "path": path,
                "protocol": "HTTP/1.1",
                "sourceIp": "192.0.2.1",
                "userAgent": "curl/8",
            },
            "requestId": "one",
            "routeKey": "$default",
            "stage": "$default",
            "time": "02/Dec/2026:00:00:00 +0000",
            "timeEpoch": 1796169600000_u64,
        },
        "isBase64Encoded": false,
    })
}

#[tokio::test]
async fn the_lambda_serves_the_metadata_document_from_its_settings() {
    let answer = invoke(event("GET", "/.well-known/zae-tunnel")).await;

    assert_eq!(answer["statusCode"], 200);
    assert_eq!(answer["headers"]["content-type"], "application/json");
    assert_eq!(answer["isBase64Encoded"], false);
    let document: Value = serde_json::from_str(answer["body"].as_str().unwrap()).unwrap();
    assert_eq!(document["build"], "the-build");
    assert_eq!(document["client_id"], "the-client");
    assert_eq!(
        document["scope"],
        "https://abcde12345.execute-api.us-east-1.amazonaws.com/broker"
    );
    assert_eq!(
        document["post_logout_redirect_uris"],
        json!([
            "http://127.0.0.1:21894/signed-out",
            "http://127.0.0.1:26631/signed-out",
        ])
    );
    let server = &document["authorization_server"];
    assert_eq!(server["issuer"], "https://pool.example/us-east-1_Pool");
    assert_eq!(
        server["authorization_endpoint"],
        "https://sign-in.example/oauth2/authorize"
    );
}

#[tokio::test]
async fn the_lambda_serves_no_call_that_api_gateway_let_through_with_no_token() {
    let answer = invoke(event("GET", "/tunnels")).await;

    assert_eq!(answer["statusCode"], 401);
    let body: Value = serde_json::from_str(answer["body"].as_str().unwrap()).unwrap();
    assert_eq!(body["error"], "sign_in_needed");
}

#[tokio::test]
async fn the_lambda_answers_not_found_elsewhere() {
    let answer = invoke(event("GET", "/elsewhere")).await;

    assert_eq!(answer["statusCode"], 404);
}

#[test]
fn the_lambda_stops_at_its_start_when_a_life_or_a_limit_is_no_number() {
    for setting in [
        "ZAE_TUNNEL_CODE_MINUTES",
        "ZAE_TUNNEL_CODE_LIMIT",
        "ZAE_TUNNEL_GRANT_MINUTES",
        "ZAE_TUNNEL_LIVE_SESSION_LIMIT",
        "ZAE_TUNNEL_START_LIMIT",
        "ZAE_TUNNEL_DEPLOYMENT_START_LIMIT",
    ] {
        for number in ["", "0", "-1", "1.5", "ten", "1000000000000000000"] {
            let mut program = Command::new(PROGRAM);
            lambda(&mut program, "127.0.0.1:9");
            program
                .envs(SETTINGS)
                .env(setting, number)
                .stderr(Stdio::piped());
            let Output { status, stderr, .. } = program.output().unwrap();

            assert!(!status.success(), "{setting} {number}");
            let stderr = String::from_utf8_lossy(&stderr);
            assert!(stderr.contains(setting), "{stderr}");
        }
    }
}

#[test]
fn the_lambda_stops_at_its_start_when_it_has_no_key_to_sign_grants_with() {
    let mut program = Command::new(PROGRAM);
    lambda(&mut program, "127.0.0.1:9");
    program
        .envs(SETTINGS)
        .env("ZAE_TUNNEL_GRANT_KEYS", " ")
        .stderr(Stdio::piped());
    let Output { status, stderr, .. } = program.output().unwrap();

    assert!(!status.success());
    let stderr = String::from_utf8_lossy(&stderr);
    assert!(stderr.contains("ZAE_TUNNEL_GRANT_KEYS"), "{stderr}");
}

#[test]
fn the_lambda_stops_at_its_start_when_a_setting_is_missing() {
    for (missing, _) in SETTINGS {
        let mut program = Command::new(PROGRAM);
        lambda(&mut program, "127.0.0.1:9");
        program
            .envs(SETTINGS)
            .env_remove(missing)
            .stderr(Stdio::piped());
        let Output { status, stderr, .. } = program.output().unwrap();

        assert!(!status.success(), "{missing}");
        let stderr = String::from_utf8_lossy(&stderr);
        assert!(stderr.contains(missing), "{stderr}");
    }
}

#[tokio::test]
async fn the_lambda_serves_an_outside_issuers_document_from_its_settings() {
    let path = "/.well-known/oauth-protected-resource";
    let answer = invoke_with(event("GET", path), outside()).await;

    assert_eq!(answer["statusCode"], 200);
    let document: Value = serde_json::from_str(answer["body"].as_str().unwrap()).unwrap();
    assert_eq!(
        document["authorization_servers"],
        json!(["https://issuer.example/tenant"])
    );
    assert_eq!(
        document["scopes_supported"],
        json!(["tunnels", "offline_access", "email"])
    );
    let ours = document["zae_tunnel"].as_object().unwrap();
    assert!(!ours.contains_key("client_id"), "{ours:?}");
    assert!(!ours.contains_key("lowest_client_version"), "{ours:?}");

    let mut settings = outside();
    settings.extend([
        ("ZAE_TUNNEL_CLIENT_ID", "a-registration"),
        ("ZAE_TUNNEL_LOWEST_CLIENT_VERSION", "0.2.0"),
    ]);
    let answer = invoke_with(event("GET", path), settings).await;
    let document: Value = serde_json::from_str(answer["body"].as_str().unwrap()).unwrap();
    assert_eq!(document["zae_tunnel"]["client_id"], "a-registration");
    assert_eq!(document["zae_tunnel"]["lowest_client_version"], "0.2.0");

    let answer = invoke_with(event("GET", "/.well-known/zae-tunnel"), outside()).await;
    assert_eq!(answer["statusCode"], 404);
}

/// Each refusal of the construct's at synthesis, again as the Lambda starts (spec #360,
/// decision 43), and a Lambda told of two issuers.
#[test]
fn the_lambda_stops_at_its_start_when_its_outside_issuer_is_not_one_it_can_take() {
    for (setting, value, said) in [
        (
            "ZAE_TUNNEL_ISSUER_AT",
            "http://issuer.example",
            "ZAE_TUNNEL_ISSUER_AT",
        ),
        (
            "ZAE_TUNNEL_ISSUER_AT",
            "https://user:secret@issuer.example",
            "ZAE_TUNNEL_ISSUER_AT",
        ),
        (
            "ZAE_TUNNEL_ISSUER_AT",
            "https://issuer.example?a=b",
            "ZAE_TUNNEL_ISSUER_AT",
        ),
        (
            "ZAE_TUNNEL_ISSUER_AT",
            "https://issuer.example#a",
            "ZAE_TUNNEL_ISSUER_AT",
        ),
        ("ZAE_TUNNEL_SCOPE", "", "ZAE_TUNNEL_SCOPE"),
        ("ZAE_TUNNEL_SCOPE", " ", "ZAE_TUNNEL_SCOPE"),
        ("ZAE_TUNNEL_SCOPE", "two words", "ZAE_TUNNEL_SCOPE"),
        (
            "ZAE_TUNNEL_OTHER_SCOPES",
            "email tunnels",
            "ZAE_TUNNEL_OTHER_SCOPES",
        ),
        (
            "ZAE_TUNNEL_OTHER_SCOPES",
            "email email",
            "ZAE_TUNNEL_OTHER_SCOPES",
        ),
        ("ZAE_TUNNEL_CLIENT_ID", "", "ZAE_TUNNEL_CLIENT_ID"),
        // Ticket #387.
        ("ZAE_TUNNEL_SUBJECT_CLAIM", "", "ZAE_TUNNEL_SUBJECT_CLAIM"),
        (
            "ZAE_TUNNEL_ISSUER",
            "https://pool.example/us-east-1_Pool",
            "ZAE_TUNNEL_ISSUER",
        ),
    ] {
        let mut program = Command::new(PROGRAM);
        lambda(&mut program, "127.0.0.1:9");
        program
            .envs(outside())
            .env(setting, value)
            .stderr(Stdio::piped());
        let Output { status, stderr, .. } = program.output().unwrap();

        assert!(!status.success(), "{setting} {value:?}");
        let stderr = String::from_utf8_lossy(&stderr);
        assert!(stderr.contains(said), "{setting} {value:?}: {stderr}");
    }
    for missing in ["ZAE_TUNNEL_SCOPE", "ZAE_TUNNEL_ADDRESSES"] {
        let mut program = Command::new(PROGRAM);
        lambda(&mut program, "127.0.0.1:9");
        program
            .envs(outside())
            .env_remove(missing)
            .stderr(Stdio::piped());
        let Output { status, stderr, .. } = program.output().unwrap();

        assert!(!status.success(), "{missing}");
        let stderr = String::from_utf8_lossy(&stderr);
        assert!(stderr.contains(missing), "{stderr}");
    }
}

/// The construct's own pool names its owners by `sub` alone, as release 0.1.0 did, and
/// has no setting for another claim: a Lambda told of one there stops, rather than name
/// its owners as nobody asked (ticket #387; #291, point 5).
#[test]
fn the_lambda_stops_at_its_start_when_told_of_a_subject_claim_at_its_own_pool() {
    let mut program = Command::new(PROGRAM);
    lambda(&mut program, "127.0.0.1:9");
    program
        .envs(SETTINGS)
        .env("ZAE_TUNNEL_SUBJECT_CLAIM", "oid")
        .stderr(Stdio::piped());
    let Output { status, stderr, .. } = program.output().unwrap();

    assert!(!status.success());
    let stderr = String::from_utf8_lossy(&stderr);
    assert!(stderr.contains("ZAE_TUNNEL_SUBJECT_CLAIM"), "{stderr}");
}

/// A Lambda told of another claim names the caller by it alone: a token with a `sub`
/// and none of the claim named is nobody's, and is refused before any call of AWS's
/// (ticket #387).
#[tokio::test]
async fn the_lambda_takes_the_subject_from_the_claim_it_is_told_of() {
    let mut event = event("GET", "/tunnels");
    event["requestContext"]["authorizer"] = json!({
        "jwt": {
            "claims": {
                "aud": "https://abcde12345.execute-api.us-east-1.amazonaws.com",
                "iss": "https://issuer.example/tenant",
                "scope": "tunnels",
                "sub": "alice",
            },
            "scopes": ["tunnels"],
        },
    });
    let mut settings = outside();
    settings.push(("ZAE_TUNNEL_SUBJECT_CLAIM", "oid"));

    let answer = invoke_with(event, settings).await;

    assert_eq!(answer["statusCode"], 401, "{answer}");
    let body: Value = serde_json::from_str(answer["body"].as_str().unwrap()).unwrap();
    assert_eq!(body["error"], "sign_in_needed");
}
