//! Checking a mapping and starting a session: the handler, with its AWS clients pointed
//! at AWS's emulator.
#![cfg(target_os = "linux")]
// The other tests' helpers, each of which uses a part of them.
#![allow(dead_code)]

mod emulator;
mod faults;
mod gateway;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use emulator::{Answer, Deployment, NOISE, TUNNEL_X, jwk};
use faults::{Fault, SECRET};
use gateway::event;
use serde_json::{Value, json};
use zae_tunnel_grant::{Grant, Keys, Protocol};

/// The life of a registration code here.
const LIFE: Duration = Duration::from_secs(600);

/// Two people, by their Cognito user ids.
const ALICE: &str = "11111111-2222-3333-4444-555555555555";
const BOB: &str = "66666666-7777-8888-9999-000000000000";

/// Where a client's public key is.
const CLIENT_X: &str = "hSDwCYkwp1R0i33ctD73Wg2_Og0mOBr066SpjqqbTmo";

/// What a client sends to start a session.
fn request(tunnel: &str, mapping: &str) -> Value {
    json!({
        "tunnel": tunnel,
        "mapping": mapping,
        "client_key": jwk(CLIENT_X),
        "protocols": [NOISE],
    })
}

async fn start(deployment: &Deployment, person: &str, request: &Value) -> Answer {
    deployment.call(person, "POST", "/sessions", request).await
}

/// The grant in an answer, as an agent that has only the broker's key set checks it.
async fn granted(deployment: &Deployment, answer: &Answer) -> Grant {
    let keys = ask_keys(deployment).await.body.to_string();
    let keys = Keys::read(keys.as_bytes()).unwrap();
    let grant = answer.body["grant"].as_str().unwrap();
    keys.check(grant.as_bytes()).unwrap()
}

fn now() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    now.as_secs()
}

#[tokio::test]
async fn a_start_gives_the_owner_a_session_with_a_grant_that_the_agent_admits() {
    let deployment = Deployment::new().await;
    let node = deployment.node().await;
    let code = deployment.reported(ALICE, "home", &node).await;
    let asked = now();

    let answer = start(&deployment, ALICE, &request("home", "web")).await;

    assert_eq!(answer.status, 201, "{answer:?}");
    let sessions = deployment.active_sessions().await;
    assert_eq!(sessions.len(), 1, "{sessions:?}");
    assert_eq!(sessions[0].target(), Some(&*node));
    // All that a client opens a session with, and nothing else.
    let mut members: Vec<_> = answer.body.as_object().unwrap().keys().collect();
    members.sort();
    assert_eq!(
        members,
        ["grant", "session", "stream_url", "token", "tunnel_key"]
    );
    let url = answer.body["stream_url"].as_str().unwrap();
    assert!(url.starts_with("wss://"), "{url}");
    assert!(url.contains(sessions[0].session_id().unwrap()), "{url}");
    assert!(!answer.body["token"].as_str().unwrap().is_empty());
    assert_eq!(answer.body["tunnel_key"], jwk(TUNNEL_X));

    let grant = granted(&deployment, &answer).await;
    assert_eq!(grant.tunnel, code.tunnel.as_str());
    assert_eq!(grant.mapping, "web");
    assert_eq!(grant.owner, format!("user:{ALICE}"));
    assert_eq!(
        serde_json::to_value(grant.client_key).unwrap(),
        jwk(CLIENT_X)
    );
    assert_eq!(grant.protocol, Protocol::NoiseIk);
    let lives = grant.expires - asked;
    assert!((3600..=3610).contains(&lives), "{lives}");
    // It names its key, which is the one of the set.
    let signed = answer.body["grant"].as_str().unwrap();
    let header = BASE64_URL_SAFE_NO_PAD.decode(signed.split('.').next().unwrap());
    let header: Value = serde_json::from_slice(&header.unwrap()).unwrap();
    let [id] = &key_ids(&deployment).await[..] else {
        panic!("not one key");
    };
    assert_eq!(header, json!({"alg": "ES256", "kid": id}));
}

async fn check(deployment: &Deployment, person: &str, tunnel: &str, mapping: &str) -> Answer {
    let target = json!({"tunnel": tunnel, "mapping": mapping});
    deployment.call(person, "POST", "/check", &target).await
}

/// What there is of sessions: those that AWS has, and the records of a person's.
async fn sessions(deployment: &Deployment, person: &str) -> (usize, usize) {
    let active = deployment.active_sessions().await.len();
    (active, deployment.session_records(person).await.len())
}

#[tokio::test]
async fn the_check_says_yes_to_a_mapping_of_the_callers_own_tunnel_and_starts_nothing() {
    let deployment = Deployment::new().await;
    let code = deployment.code(ALICE, "home").await;
    deployment.register(&code, ALICE).await;

    let answer = check(&deployment, ALICE, "home", "web").await;

    assert_eq!(answer.status, 200, "{answer:?}");
    assert_eq!(answer.body, json!({"tunnel": "home", "mapping": "web"}));
    assert_eq!(sessions(&deployment, ALICE).await, (0, 0));
}

/// A tunnel of Bob's, and of Alice's: one with a mapping, one whose code is not used yet,
/// and one whose code ran out. Returns what Alice has no mapping of.
async fn nothing_of_alices(deployment: &Deployment) -> [(&'static str, &'static str); 6] {
    deployment.code(ALICE, "ran-out").await;
    deployment.clock.advance(LIFE);
    deployment.code(ALICE, "waiting").await;
    let own = deployment.code(ALICE, "home").await;
    deployment.register(&own, ALICE).await;
    let bobs = deployment.code(BOB, "office").await;
    deployment.register(&bobs, BOB).await;
    [
        ("nowhere", "web"),
        // Bob's.
        ("office", "web"),
        ("home", "ssh"),
        ("home", ""),
        ("waiting", "web"),
        ("ran-out", "web"),
    ]
}

#[tokio::test]
async fn the_check_refuses_what_is_not_there_and_what_is_someone_elses_with_one_answer() {
    let deployment = Deployment::new().await;

    let mut refused = Vec::new();
    for (tunnel, mapping) in nothing_of_alices(&deployment).await {
        refused.push(check(&deployment, ALICE, tunnel, mapping).await);
    }

    for answer in &refused {
        assert_eq!(answer.status, 404, "{answer:?}");
        assert_eq!(answer.body["error"], "no_such_mapping");
        // In every header too.
        assert_eq!(answer, &refused[0]);
    }
    let told = refused[0].body.to_string();
    assert!(!told.contains("office") && !told.contains("home"), "{told}");
    // They are there for who has them.
    assert_eq!(check(&deployment, BOB, "office", "web").await.status, 200);
    assert_eq!(check(&deployment, ALICE, "home", "web").await.status, 200);
}

#[tokio::test]
async fn a_check_that_is_not_one_is_refused_with_the_reason() {
    let deployment = Deployment::new().await;
    for (body, reason) in [
        ("", "EOF"),
        (r#"["home","web"]"#, "expected a map"),
        ("{}", "`tunnel`"),
        (r#"{"tunnel":"home"}"#, "`mapping`"),
        (r#"{"tunnel":"home","mapping":1}"#, "expected a string"),
        (r#"{"tunnel":"Home","mapping":"web"}"#, "lower case letters"),
        (
            &json!({"tunnel": "home", "mapping": "a".repeat(5000)}).to_string(),
            "4096 bytes",
        ),
    ] {
        let answer = deployment
            .event(&event(ALICE, "POST", "/check", body))
            .await;
        assert_eq!(answer.status, 400, "{body:.40} {answer:?}");
        assert_eq!(answer.body["error"], "invalid_request");
        let message = answer.body["message"].as_str().unwrap();
        assert!(message.contains(reason), "{body:.40} {message}");
    }
}

#[tokio::test]
async fn a_start_refuses_what_is_not_there_and_what_is_someone_elses_with_one_answer() {
    let deployment = Deployment::new().await;
    let targets = nothing_of_alices(&deployment).await;
    // Both could be started by whoever has them.
    let node = deployment.node().await;
    deployment.reported(BOB, "shed", &node).await;
    deployment.reported(ALICE, "desk", &node).await;

    let mut refused = Vec::new();
    for (tunnel, mapping) in targets
        .into_iter()
        .chain([("shed", "web"), ("desk", "ssh")])
    {
        // Her own that never reported is another answer, below.
        if tunnel != "home" {
            refused.push(start(&deployment, ALICE, &request(tunnel, mapping)).await);
        }
    }

    for answer in &refused {
        assert_eq!(answer.status, 404, "{answer:?}");
        assert_eq!(answer.body["error"], "no_such_mapping");
        assert_eq!(answer, &refused[0]);
    }
    assert_eq!(check(&deployment, ALICE, "shed", "web").await, refused[0]);
    assert_eq!(sessions(&deployment, ALICE).await, (0, 0));
    let answer = start(&deployment, BOB, &request("shed", "web")).await;
    assert_eq!(answer.status, 201, "{answer:?}");
    // Whatever a caller says of who they are.
    let mut event = event(
        BOB,
        "POST",
        "/sessions",
        &request("desk", "web").to_string(),
    );
    event["headers"]["x-owner"] = ALICE.into();
    event["rawQueryString"] = format!("owner={ALICE}&sub={ALICE}").into();
    assert_eq!(deployment.event(&event).await, refused[0]);
}

#[tokio::test]
async fn a_tunnel_whose_agent_never_reported_its_key_is_offline() {
    let deployment = Deployment::new().await;
    let code = deployment.code(ALICE, "home").await;
    deployment.register(&code, ALICE).await;
    for mapping in ["web", "ssh"] {
        let answer = start(&deployment, ALICE, &request("home", mapping)).await;

        assert_eq!(answer.status, 409, "{answer:?}");
        assert_eq!(answer.body["error"], "tunnel_offline");
        assert_eq!(
            answer.body["message"],
            "your tunnel home is offline: its agent has not reported its key yet",
        );
    }
    assert_eq!(sessions(&deployment, ALICE).await, (0, 0));
}

/// AWS itself says that the node is not connected.
#[tokio::test]
async fn a_tunnel_whose_agent_is_not_running_is_offline_and_has_no_session_after() {
    let deployment = Deployment::new().await;
    deployment
        .reported(ALICE, "home", "mi-0123456789abcdef0")
        .await;

    let answer = start(&deployment, ALICE, &request("home", "web")).await;

    assert_eq!(answer.status, 409, "{answer:?}");
    assert_eq!(answer.body["error"], "tunnel_offline");
    assert_eq!(
        answer.body["message"],
        "your tunnel home is offline: its agent is not running",
    );
    assert_eq!(sessions(&deployment, ALICE).await, (0, 0));

    // A record that could not be removed is of no session, and goes by itself.
    deployment.faults.set("DeleteItem", Fault::Refused);
    let answer = start(&deployment, ALICE, &request("home", "web")).await;
    assert_eq!(answer.body["error"], "tunnel_offline");
    let records = deployment.session_records(ALICE).await;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].aws_id(), None);
}

#[tokio::test]
async fn the_protocol_is_the_first_of_the_tunnels_that_the_client_offers() {
    let deployment = Deployment::new().await;
    let node = deployment.node().await;
    let code = deployment.reported(ALICE, "home", &node).await;
    let cases: [(&[&str], &[&str], &str); 5] = [
        (&[NOISE], &[NOISE], NOISE),
        (&[NOISE], &["later", NOISE], NOISE),
        (&["later", NOISE], &[NOISE], NOISE),
        // Neither is one that this broker knows, and the box prefers the second.
        (&["later", NOISE], &[NOISE, "later"], "later"),
        (&["b", "a"], &["a", "b"], "b"),
    ];
    for (speaks, offers, picked) in cases {
        deployment.report_protocols(&code, ALICE, speaks).await;
        let mut request = request("home", "web");
        request["protocols"] = json!(offers);
        let answer = start(&deployment, ALICE, &request).await;

        assert_eq!(answer.status, 201, "{answer:?}");
        let grant = granted(&deployment, &answer).await;
        let protocol = serde_json::to_value(grant.protocol).unwrap();
        assert_eq!(protocol, picked, "{speaks:?} {offers:?}");
    }
}

#[tokio::test]
async fn a_client_that_has_no_protocol_in_common_with_the_agent_is_refused() {
    let deployment = Deployment::new().await;
    let node = deployment.node().await;
    let code = deployment.reported(ALICE, "home", &node).await;
    let cases: [(&[&str], &str); 4] = [
        (&[NOISE], "later"),
        (&["later"], NOISE),
        (&["later"], "LATER"),
        (&[], NOISE),
    ];
    for (speaks, offers) in cases {
        deployment.report_protocols(&code, ALICE, speaks).await;
        let mut request = request("home", "web");
        request["protocols"] = json!([offers]);
        let answer = start(&deployment, ALICE, &request).await;

        assert_eq!(answer.status, 409, "{answer:?}");
        assert_eq!(answer.body["error"], "protocol_unsupported");
        assert_eq!(
            answer.body["message"],
            "the client and the agent of your tunnel home have no protocol in common: update \
             the older one",
        );
    }
    assert_eq!(sessions(&deployment, ALICE).await, (0, 0));
}

#[tokio::test]
async fn a_start_that_is_not_one_is_refused_with_the_reason() {
    let deployment = Deployment::new().await;
    let node = deployment.node().await;
    deployment.reported(ALICE, "home", &node).await;
    let key = |member: &str, value: Value| {
        let mut key = jwk(CLIENT_X);
        key[member] = value;
        key
    };
    let many: Vec<_> = (0..17).map(|n| n.to_string()).collect();
    for (member, value, reason) in [
        ("tunnel", json!("Home"), "lower case letters"),
        ("tunnel", Value::Null, "expected a string"),
        ("mapping", json!(["web"]), "expected a string"),
        ("client_key", json!(CLIENT_X), "expected struct"),
        ("client_key", json!({}), "`kty`"),
        ("client_key", key("kty", json!("EC")), "`OKP`"),
        ("client_key", key("crv", json!("Ed25519")), "`X25519`"),
        ("client_key", key("x", json!("")), "not 32 bytes"),
        (
            "client_key",
            key("x", json!(&CLIENT_X[1..])),
            "not 32 bytes",
        ),
        (
            "client_key",
            key("x", json!(format!("{CLIENT_X}A"))),
            "not 32 bytes",
        ),
        (
            "client_key",
            key("x", json!(format!("{CLIENT_X}="))),
            "not 32 bytes",
        ),
        (
            "client_key",
            key("x", json!("a".repeat(1000))),
            "not 32 bytes",
        ),
        ("protocols", json!(NOISE), "expected a sequence"),
        ("protocols", json!([]), "from 1 to 16"),
        ("protocols", json!(many), "from 1 to 16"),
        ("protocols", json!([1]), "Protocol"),
        ("protocols", json!([""]), "printable ASCII"),
        ("protocols", json!([NOISE, "a b"]), "printable ASCII"),
        ("protocols", json!(["é"]), "printable ASCII"),
        ("protocols", json!(["a".repeat(256)]), "printable ASCII"),
        ("more", json!("a".repeat(5000)), "4096 bytes"),
    ] {
        let mut request = request("home", "web");
        request[member] = value;
        let answer = start(&deployment, ALICE, &request).await;

        let case = format!("{:.60} {reason}", request[member]);
        assert_eq!(answer.status, 400, "{case} {answer:?}");
        assert_eq!(answer.body["error"], "invalid_request");
        let message = answer.body["message"].as_str().unwrap();
        assert!(message.contains(reason), "{case}: {message}");
    }
    for member in ["tunnel", "mapping", "client_key", "protocols"] {
        let mut request = request("home", "web");
        request.as_object_mut().unwrap().remove(member);
        let answer = start(&deployment, ALICE, &request).await;
        assert_eq!(answer.status, 400, "{answer:?}");
        let message = answer.body["message"].as_str().unwrap();
        assert!(message.contains(&format!("`{member}`")), "{message}");
    }
    assert_eq!(sessions(&deployment, ALICE).await, (0, 0));
    // The most that is taken.
    let mut request = request("home", "web");
    request["protocols"] = json!(many[..16]);
    let answer = start(&deployment, ALICE, &request).await;
    assert_eq!(answer.body["error"], "protocol_unsupported", "{answer:?}");
}

/// Asks for the key set, with no token.
async fn ask_keys(deployment: &Deployment) -> Answer {
    deployment.open("GET", "/.well-known/jwks.json").await
}

/// The ids of the keys the broker serves.
async fn key_ids(deployment: &Deployment) -> Vec<String> {
    let answer = ask_keys(deployment).await;
    assert_eq!(answer.status, 200, "{answer:?}");
    let keys = answer.body["keys"].as_array().unwrap();
    let ids = keys.iter().map(|key| key["kid"].as_str().unwrap().into());
    ids.collect()
}

#[tokio::test]
async fn the_key_set_is_served_with_no_token_and_names_each_key_by_an_id_that_stays() {
    let mut deployment = Deployment::new().await;

    let answer = ask_keys(&deployment).await;

    assert_eq!(answer.status, 200, "{answer:?}");
    assert_eq!(answer.headers["content-type"], "application/jwk-set+json");
    assert_eq!(answer.headers["cache-control"], "public, max-age=300");
    let keys = answer.body["keys"].as_array().unwrap();
    assert_eq!(keys.len(), 1, "{answer:?}");
    for (member, value) in [
        ("kty", "EC"),
        ("crv", "P-256"),
        ("alg", "ES256"),
        ("use", "sig"),
    ] {
        assert_eq!(keys[0][member], value);
    }
    let [first] = &key_ids(&deployment).await[..] else {
        panic!("not one key");
    };
    // The id is the key's own, and says nothing of the account.
    assert!(
        !answer
            .body
            .to_string()
            .contains(&deployment.settings.grant_key)
    );

    // Another process of the broker, with one key more.
    deployment.add_grant_key().await;
    let ids = key_ids(&deployment).await;
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
    assert_eq!(&ids[1], first);
}

#[tokio::test]
async fn the_key_set_is_whole_or_not_there_and_asks_aws_for_each_key_once() {
    let mut deployment = Deployment::new().await;
    deployment.add_grant_key().await;
    for fault in [Fault::Refused, Fault::Lost] {
        deployment.faults.set("GetPublicKey", fault);
        let answer = ask_keys(&deployment).await;
        assert_eq!(answer.status, 503, "{answer:?}");
        assert_eq!(answer.body["error"], "unavailable");
        for internal in SECRET.split(", ").chain(["GetPublicKey", "Exception"]) {
            assert!(!answer.body.to_string().contains(internal), "{answer:?}");
        }
        assert_eq!(answer.headers.get("cache-control"), None);
    }

    deployment.faults.clear();
    let ids = key_ids(&deployment).await;
    deployment.faults.set("GetPublicKey", Fault::Refused);
    assert_eq!(key_ids(&deployment).await, ids);
}
