//! Checking a service and starting a session: the handler, with its AWS clients pointed
//! at AWS's emulator.
#![cfg(target_os = "linux")]

mod emulator;
#[allow(dead_code)]
mod faults;
mod gateway;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aws_sdk_dynamodb::types::AttributeValue;
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use emulator::{Answer, Deployment, HYBRID, NOISE, TUNNEL_X, jwk};
use faults::{Fault, SECRET};
use gateway::event;
use serde_json::{Value, json};
use zae_tunnel_grant::{Grant, Keys, Protocol};
use zae_tunnel_types::Kept;

/// The life of a registration code here.
const LIFE: Duration = Duration::from_secs(600);

/// Two people, by their Cognito user ids.
const ALICE: &str = "11111111-2222-3333-4444-555555555555";
const BOB: &str = "66666666-7777-8888-9999-000000000000";

/// Where a client's public key is.
const CLIENT_X: &str = "hSDwCYkwp1R0i33ctD73Wg2_Og0mOBr066SpjqqbTmo";

/// What a client sends to start a session.
fn request(tunnel: &str, service: &str) -> Value {
    json!({
        "tunnel": tunnel,
        "service": service,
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
    assert_eq!(grant.service, "web");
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

async fn check(deployment: &Deployment, person: &str, tunnel: &str, service: &str) -> Answer {
    let target = json!({"tunnel": tunnel, "service": service});
    deployment.call(person, "POST", "/check", &target).await
}

/// What there is of sessions: those that AWS has, and the records of a person's.
async fn sessions(deployment: &Deployment, person: &str) -> (usize, usize) {
    let active = deployment.active_sessions().await.len();
    (active, deployment.session_records(person).await.len())
}

#[tokio::test]
async fn the_check_says_yes_to_a_service_of_the_callers_own_tunnel_and_starts_nothing() {
    let deployment = Deployment::new().await;
    let code = deployment.code(ALICE, "home").await;
    deployment.register(&code, ALICE).await;

    let answer = check(&deployment, ALICE, "home", "web").await;

    assert_eq!(answer.status, 200, "{answer:?}");
    assert_eq!(answer.body, json!({"tunnel": "home", "service": "web"}));
    assert_eq!(sessions(&deployment, ALICE).await, (0, 0));
}

/// A tunnel of Bob's, and of Alice's: one with a service, one whose code is not used yet,
/// and one whose code ran out. Returns what Alice has no service of.
async fn nothing_of_alices(deployment: &Deployment) -> [(&'static str, &'static str); 5] {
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
        ("waiting", "web"),
        ("ran-out", "web"),
    ]
}

#[tokio::test]
async fn the_check_refuses_what_is_not_there_and_what_is_someone_elses_with_one_answer() {
    let deployment = Deployment::new().await;

    let mut refused = Vec::new();
    for (tunnel, service) in nothing_of_alices(&deployment).await {
        refused.push(check(&deployment, ALICE, tunnel, service).await);
    }

    for answer in &refused {
        assert_eq!(answer.status, 404, "{answer:?}");
        assert_eq!(answer.body["error"], "no_such_service");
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
        (r#"{"tunnel":"home"}"#, "`service`"),
        (r#"{"tunnel":"home","service":1}"#, "expected a string"),
        (r#"{"tunnel":"Home","service":"web"}"#, "lower case letters"),
        (r#"{"tunnel":"home","service":""}"#, "a service's name"),
        (r#"{"tunnel":"home","service":"Web"}"#, "a service's name"),
        (
            &json!({"tunnel": "home", "service": "a".repeat(5000)}).to_string(),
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
    for (tunnel, service) in targets
        .into_iter()
        .chain([("shed", "web"), ("desk", "ssh")])
    {
        // Her own that never reported is another answer, below.
        if tunnel != "home" {
            refused.push(start(&deployment, ALICE, &request(tunnel, service)).await);
        }
    }

    for answer in &refused {
        assert_eq!(answer.status, 404, "{answer:?}");
        assert_eq!(answer.body["error"], "no_such_service");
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
    for service in ["web", "ssh"] {
        let answer = start(&deployment, ALICE, &request("home", service)).await;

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
        // Neither is one that this broker knows, and the device prefers the second.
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
async fn the_second_encryption_protocol_is_matched_and_kept_by_its_name() {
    let deployment = Deployment::new().await;
    let node = deployment.node().await;
    let code = deployment.reported(ALICE, "home", &node).await;
    let cases: [(&[&str], &[&str], Protocol); 4] = [
        // An agent of this release, and a client of it or of the one before.
        (&[NOISE, HYBRID], &[NOISE, HYBRID], Protocol::NoiseIk),
        (&[NOISE, HYBRID], &[NOISE], Protocol::NoiseIk),
        // A tunnel that requires the hybrid key exchange, or prefers it.
        (&[HYBRID], &[NOISE, HYBRID], Protocol::NoiseIkHfs),
        (&[HYBRID, NOISE], &[NOISE, HYBRID], Protocol::NoiseIkHfs),
    ];
    for (speaks, offers, picked) in &cases {
        deployment.report_protocols(&code, ALICE, speaks).await;
        let mut request = request("home", "web");
        request["protocols"] = json!(offers);
        let answer = start(&deployment, ALICE, &request).await;

        assert_eq!(answer.status, 201, "{answer:?}");
        let grant = granted(&deployment, &answer).await;
        assert_eq!(grant.protocol, *picked, "{speaks:?} {offers:?}");
    }
    let records = deployment.session_records(ALICE).await;
    let mut kept: Vec<_> = records.into_iter().map(|record| record.protocol).collect();
    let mut picked: Vec<_> = cases.into_iter().map(|(_, _, picked)| picked).collect();
    let name = |protocol: &Protocol| serde_json::to_string(protocol).unwrap();
    kept.sort_by_key(name);
    picked.sort_by_key(name);
    assert_eq!(kept, picked);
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
        ("service", json!(["web"]), "expected a string"),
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
    for member in ["tunnel", "service", "client_key", "protocols"] {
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

#[tokio::test]
async fn a_grant_lives_as_long_as_the_deployment_says_and_names_the_key_that_signs_now() {
    let mut deployment = Deployment::new().await;
    let node = deployment.node().await;
    deployment.reported(ALICE, "home", &node).await;
    let before = start(&deployment, ALICE, &request("home", "web")).await;
    deployment.grants_live(Duration::from_secs(120));
    deployment.add_grant_key().await;
    let asked = now();

    let after = start(&deployment, ALICE, &request("home", "web")).await;

    let lives = granted(&deployment, &after).await.expires - asked;
    assert!((120..=130).contains(&lives), "{lives}");
    // A grant of the key before is still one that the agent knows.
    granted(&deployment, &before).await;
    let key = |answer: &Answer| {
        let signed = answer.body["grant"].as_str().unwrap();
        signed.split('.').next().unwrap().to_owned()
    };
    assert_ne!(key(&after), key(&before));
}

/// What a resume, a further grant, the caps and a removal read.
#[tokio::test]
async fn a_session_is_recorded_for_its_owner_and_holds_no_token() {
    let deployment = Deployment::new().await;
    let node = deployment.node().await;
    let code = deployment.reported(ALICE, "home", &node).await;
    let asked = now();

    let answer = start(&deployment, ALICE, &request("home", "web")).await;

    let records = deployment.session_records(ALICE).await;
    let [record] = &records[..] else {
        panic!("{records:?}");
    };
    assert_eq!(answer.body["session"], record.id.as_str());
    assert_eq!(record.tunnel, code.tunnel);
    assert_eq!(record.name, code.name);
    assert_eq!(record.node, node);
    assert_eq!(
        serde_json::to_value(record.client_key).unwrap(),
        jwk(CLIENT_X)
    );
    assert_eq!(record.protocol, Protocol::NoiseIk);
    assert!((asked..=asked + 10).contains(&record.started));
    // It is AWS's session, which can be resumed and ended by it.
    let sessions = deployment.active_sessions().await;
    let aws_id = record.aws_id().unwrap();
    assert_eq!(sessions[0].session_id(), Some(aws_id));
    assert_eq!(sessions[0].reason(), Some(record.id.as_str()));
    let resume = deployment.ssm.resume_session().session_id(aws_id).send();
    assert!(resume.await.unwrap().token_value.is_some());

    let stored = format!("{:?}", deployment.query(ALICE).await);
    for secret in ["token", "grant", "stream_url"] {
        let secret = answer.body[secret].as_str().unwrap();
        assert!(!stored.contains(secret), "{stored}");
    }
    // A person's tunnels are listed as before, and another has nothing of it.
    assert_eq!(deployment.list(ALICE).await.len(), 1);
    assert_eq!(deployment.session_records(BOB).await, []);
}

/// Asks for a grant for a service within a session.
async fn further(deployment: &Deployment, person: &str, session: &str, service: &str) -> Answer {
    let request = json!({"session": session, "service": service});
    deployment.call(person, "POST", "/grants", &request).await
}

/// A session to a tunnel of a person's, by what the broker calls it.
async fn started(deployment: &Deployment, person: &str, tunnel: &str) -> String {
    let answer = start(deployment, person, &request(tunnel, "web")).await;
    assert_eq!(answer.status, 201, "{answer:?}");
    answer.body["session"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn a_further_grant_is_for_another_service_within_the_session_and_starts_nothing() {
    let deployment = Deployment::new().await;
    let node = deployment.node().await;
    let code = deployment.reported(ALICE, "home", &node).await;
    let session = started(&deployment, ALICE, "home").await;
    // The device has another since the session started.
    deployment
        .report_services(&code, ALICE, &["web", "ssh"])
        .await;
    let before = deployment.session_records(ALICE).await;
    let asked = now();

    let answer = further(&deployment, ALICE, &session, "ssh").await;

    assert_eq!(answer.status, 201, "{answer:?}");
    // Nothing else, and nothing that opens a session.
    let members: Vec<_> = answer.body.as_object().unwrap().keys().collect();
    assert_eq!(members, ["grant"]);
    let grant = granted(&deployment, &answer).await;
    assert_eq!(grant.tunnel, code.tunnel.as_str());
    assert_eq!(grant.service, "ssh");
    assert_eq!(grant.owner, format!("user:{ALICE}"));
    assert_eq!(
        serde_json::to_value(grant.client_key).unwrap(),
        jwk(CLIENT_X)
    );
    assert_eq!(grant.protocol, Protocol::NoiseIk);
    let lives = grant.expires - asked;
    assert!((3600..=3610).contains(&lives), "{lives}");
    // As many as before, and as they were.
    assert_eq!(sessions(&deployment, ALICE).await, (1, 1));
    assert_eq!(deployment.session_records(ALICE).await, before);

    // Another for the same one is given too.
    for service in ["web", "ssh"] {
        let answer = further(&deployment, ALICE, &session, service).await;
        assert_eq!(answer.status, 201, "{answer:?}");
    }
    assert_eq!(sessions(&deployment, ALICE).await, (1, 1));
}

#[tokio::test]
async fn a_further_grant_is_refused_for_a_session_that_is_not_the_callers_with_one_answer() {
    let deployment = Deployment::new().await;
    let node = deployment.node().await;
    deployment.reported(ALICE, "home", &node).await;
    deployment.reported(BOB, "home", &node).await;
    let alices = started(&deployment, ALICE, "home").await;
    let bobs = started(&deployment, BOB, "home").await;
    // Nobody was given one that nobody knows the outcome of.
    deployment.faults.set("StartSession", Fault::LostOnce);
    let lost = start(&deployment, ALICE, &request("home", "web")).await;
    assert_eq!(lost.status, 503, "{lost:?}");
    let records = deployment.session_records(ALICE).await;
    let unknown = records.iter().find(|record| record.aws_id().is_none());
    let unknown = unknown.unwrap().id.to_string();

    let mut refused = Vec::new();
    for session in [
        &*bobs,
        &unknown,
        "8a1c2d3e-4a55-4a7c-9a53-2c1f1f0b7d11",
        "",
        // More than a key of the table's can be.
        &"a".repeat(1025),
    ] {
        refused.push(further(&deployment, ALICE, session, "web").await);
    }

    for answer in &refused {
        assert_eq!(answer.status, 404, "{answer:?}");
        assert_eq!(answer.body["error"], "no_such_session");
        assert_eq!(answer, &refused[0]);
    }
    // Whatever a caller says of who they are.
    let body = json!({"session": bobs, "service": "web"}).to_string();
    let mut event = event(ALICE, "POST", "/grants", &body);
    event["headers"]["x-owner"] = BOB.into();
    event["rawQueryString"] = format!("owner={BOB}&sub={BOB}").into();
    assert_eq!(deployment.event(&event).await, refused[0]);
    // They are there for who has them.
    for (person, session) in [(ALICE, alices), (BOB, bobs)] {
        let answer = further(&deployment, person, &session, "web").await;
        assert_eq!(answer.status, 201, "{answer:?}");
    }
}

#[tokio::test]
async fn a_further_grant_is_refused_for_a_service_that_is_not_the_sessions_tunnels() {
    let deployment = Deployment::new().await;
    let node = deployment.node().await;
    let home = deployment.reported(ALICE, "home", &node).await;
    let desk = deployment.reported(ALICE, "desk", &node).await;
    deployment.report_services(&desk, ALICE, &["ssh"]).await;
    let session = started(&deployment, ALICE, "home").await;
    let refused = async |service: &str| {
        let answer = further(&deployment, ALICE, &session, service).await;
        assert_eq!(answer.status, 404, "{service} {answer:?}");
        assert_eq!(answer.body["error"], "no_such_service", "{service}");
    };

    // Her own, and another tunnel's.
    refused("ssh").await;
    refused("nowhere").await;
    // The device decides.
    deployment.report_services(&home, ALICE, &["ssh"]).await;
    refused("web").await;

    // The name is another tunnel's now, which has that service.
    deployment.report_services(&home, ALICE, &["web"]).await;
    let answer = further(&deployment, ALICE, &session, "web").await;
    assert_eq!(answer.status, 201, "{answer:?}");
    let another = AttributeValue::S("another-tunnel".into());
    deployment.change(&home, ALICE, "id", another).await;
    refused("web").await;
}

#[tokio::test]
async fn a_further_grant_that_is_not_asked_for_as_one_is_refused_with_the_reason() {
    let deployment = Deployment::new().await;
    for (body, reason) in [
        ("", "EOF"),
        ("{}", "`session`"),
        (r#"{"session":"one"}"#, "`service`"),
        (r#"{"session":1,"service":"web"}"#, "expected a string"),
        (r#"{"session":"one","service":"Web"}"#, "a service's name"),
        (
            &json!({"session": "one", "service": "web", "more": "a".repeat(5000)}).to_string(),
            "4096 bytes",
        ),
    ] {
        let event = event(ALICE, "POST", "/grants", body);
        let answer = deployment.event(&event).await;
        assert_eq!(answer.status, 400, "{body:.40} {answer:?}");
        assert_eq!(answer.body["error"], "invalid_request");
        let message = answer.body["message"].as_str().unwrap();
        assert!(message.contains(reason), "{body:.40} {message}");
    }
}

#[tokio::test]
async fn a_further_grant_that_aws_does_not_sign_tells_the_caller_nothing_of_it() {
    for call in ["Query", "GetPublicKey", "Sign"] {
        let mut deployment = online().await;
        let session = started(&deployment, ALICE, "home").await;
        // A broker that has not asked for the key yet.
        deployment.grants_live(Duration::from_secs(3600));
        deployment.faults.set(call, Fault::Refused);

        let answer = further(&deployment, ALICE, &session, "web").await;

        assert_eq!(answer.status, 503, "{call} {answer:?}");
        assert_eq!(answer.body["error"], "unavailable");
        for internal in SECRET.split(", ").chain([call, "Exception"]) {
            assert!(!answer.body.to_string().contains(internal), "{answer:?}");
        }
        deployment.faults.clear();
        let answer = further(&deployment, ALICE, &session, "web").await;
        assert_eq!(answer.status, 201, "{call} {answer:?}");
        assert_eq!(sessions(&deployment, ALICE).await, (1, 1), "{call}");
    }
}

/// Asks for a new stream address and token of a session.
async fn resume(deployment: &Deployment, person: &str, session: &str) -> Answer {
    let request = json!({"session": session});
    deployment.call(person, "POST", "/resume", &request).await
}

#[tokio::test]
async fn a_resume_gives_the_owner_a_new_token_for_the_session_and_starts_nothing() {
    let deployment = online().await;
    let answer = start(&deployment, ALICE, &request("home", "web")).await;
    let session = answer.body["session"].as_str().unwrap();
    let before = deployment.session_records(ALICE).await;

    let resumed = resume(&deployment, ALICE, session).await;

    assert_eq!(resumed.status, 200, "{resumed:?}");
    // What opens its stream, and nothing else: the grant and the keys stay as they are.
    let members: Vec<_> = resumed.body.as_object().unwrap().keys().collect();
    assert_eq!(members, ["stream_url", "token"]);
    let aws_id = before[0].aws_id().unwrap();
    let url = resumed.body["stream_url"].as_str().unwrap();
    assert!(url.starts_with("wss://") && url.contains(aws_id), "{url}");
    let token = resumed.body["token"].as_str().unwrap();
    assert!(!token.is_empty());
    assert_ne!(resumed.body["token"], answer.body["token"]);
    // As many as before, and as they were.
    assert_eq!(sessions(&deployment, ALICE).await, (1, 1));
    assert_eq!(deployment.session_records(ALICE).await, before);
    // The token is this answer's alone.
    let stored = format!("{:?}", deployment.query(ALICE).await);
    assert!(!stored.contains(token), "{stored}");

    // However often.
    let again = resume(&deployment, ALICE, session).await;
    assert_eq!(again.status, 200, "{again:?}");
    assert_eq!(sessions(&deployment, ALICE).await, (1, 1));
}

/// Has a session ended.
async fn terminate(deployment: &Deployment, person: &str, session: &str) -> Answer {
    let request = json!({"session": session});
    deployment
        .call(person, "POST", "/terminate", &request)
        .await
}

#[tokio::test]
async fn a_termination_ends_the_owners_session_and_leaves_another_as_it_is() {
    let deployment = online().await;
    let session = started(&deployment, ALICE, "home").await;
    let other = started(&deployment, ALICE, "home").await;

    let answer = terminate(&deployment, ALICE, &session).await;

    assert_eq!(answer.status, 200, "{answer:?}");
    assert_eq!(answer.body, json!({"session": session}));
    assert_eq!(sessions(&deployment, ALICE).await, (1, 1));
    let record = deployment.session_records(ALICE).await.remove(0);
    assert_eq!(record.id.as_str(), other);
    let active = deployment.active_sessions().await;
    assert_eq!(active[0].session_id(), record.aws_id());

    // It is none of the caller's any more.
    for answer in [
        resume(&deployment, ALICE, &session).await,
        terminate(&deployment, ALICE, &session).await,
        further(&deployment, ALICE, &session, "web").await,
    ] {
        assert_eq!(answer.status, 404, "{answer:?}");
        assert_eq!(answer.body["error"], "no_such_session");
    }
    let answer = resume(&deployment, ALICE, &other).await;
    assert_eq!(answer.status, 200, "{answer:?}");
}

#[tokio::test]
async fn a_session_that_is_not_the_callers_is_neither_resumed_nor_ended_with_one_answer() {
    let deployment = online().await;
    let node = deployment.node().await;
    deployment.reported(BOB, "home", &node).await;
    let alices = started(&deployment, ALICE, "home").await;
    let bobs = started(&deployment, BOB, "home").await;
    // Nobody was given one that nobody knows the outcome of.
    deployment.faults.set("StartSession", Fault::LostOnce);
    start(&deployment, ALICE, &request("home", "web")).await;
    let records = deployment.session_records(ALICE).await;
    let unknown = records.iter().find(|record| record.aws_id().is_none());
    let unknown = unknown.unwrap().id.to_string();

    let mut refused = Vec::new();
    for session in [
        &*bobs,
        &unknown,
        "8a1c2d3e-4a55-4a7c-9a53-2c1f1f0b7d11",
        "",
        // More than a key of the table's can be.
        &"a".repeat(1025),
    ] {
        refused.push(resume(&deployment, ALICE, session).await);
        refused.push(terminate(&deployment, ALICE, session).await);
    }
    // Whatever a caller says of who they are.
    for path in ["/resume", "/terminate"] {
        let body = json!({"session": bobs, "owner": BOB}).to_string();
        let mut event = event(ALICE, "POST", path, &body);
        event["headers"]["x-owner"] = BOB.into();
        event["rawQueryString"] = format!("owner={BOB}&sub={BOB}").into();
        refused.push(deployment.event(&event).await);
    }

    for answer in &refused {
        assert_eq!(answer.status, 404, "{answer:?}");
        assert_eq!(answer.body["error"], "no_such_session");
        assert_eq!(answer, &refused[0]);
    }
    assert_eq!(sessions(&deployment, ALICE).await, (3, 2));
    assert_eq!(deployment.session_records(BOB).await.len(), 1);
    // They are there for who has them.
    for (person, session) in [(ALICE, alices), (BOB, bobs)] {
        let answer = resume(&deployment, person, &session).await;
        assert_eq!(answer.status, 200, "{answer:?}");
        let answer = terminate(&deployment, person, &session).await;
        assert_eq!(answer.status, 200, "{answer:?}");
    }
    assert_eq!(deployment.active_sessions().await.len(), 1);
}

/// Ends a session with the account's own credentials, as the broker never learns of.
async fn end_outside(deployment: &Deployment) {
    let session = deployment.active_sessions().await.remove(0);
    let ended = deployment.ssm.terminate_session();
    let ended = ended.session_id(session.session_id().unwrap()).send().await;
    ended.unwrap();
}

#[tokio::test]
async fn a_session_that_ended_is_not_resumed_and_its_record_goes() {
    let deployment = online().await;
    let session = started(&deployment, ALICE, "home").await;
    end_outside(&deployment).await;

    let answer = resume(&deployment, ALICE, &session).await;

    assert_eq!(answer.status, 404, "{answer:?}");
    assert_eq!(answer.body["error"], "no_such_session");
    assert_eq!(sessions(&deployment, ALICE).await, (0, 0));
}

#[tokio::test]
async fn a_session_that_ended_is_terminated_again_and_its_record_goes() {
    let deployment = online().await;
    let session = started(&deployment, ALICE, "home").await;
    end_outside(&deployment).await;

    let answer = terminate(&deployment, ALICE, &session).await;

    assert_eq!(answer.status, 200, "{answer:?}");
    assert_eq!(sessions(&deployment, ALICE).await, (0, 0));
}

#[tokio::test]
async fn a_resume_or_termination_that_aws_refuses_tells_the_caller_nothing_of_it() {
    for (path, call) in [
        ("/resume", "Query"),
        ("/resume", "ResumeSession"),
        ("/terminate", "Query"),
        ("/terminate", "TerminateSession"),
    ] {
        let deployment = online().await;
        let session = started(&deployment, ALICE, "home").await;
        let request = json!({"session": session});
        for fault in [Fault::Denied, Fault::Lost] {
            deployment.faults.set(call, fault);

            let answer = deployment.call(ALICE, "POST", path, &request).await;

            assert_eq!(answer.status, 503, "{path} {call} {answer:?}");
            assert_eq!(answer.body["error"], "unavailable");
            for internal in SECRET.split(", ").chain([call, "Exception"]) {
                assert!(!answer.body.to_string().contains(internal), "{answer:?}");
            }
            deployment.faults.clear();
            assert_eq!(deployment.session_records(ALICE).await.len(), 1, "{call}");
        }
        // It can be asked for again, and to no harm where an answer was lost.
        deployment.faults.set(call, Fault::LostOnce);
        let answer = deployment.call(ALICE, "POST", path, &request).await;
        assert_eq!(answer.status, 200, "{path} {call} {answer:?}");
        let left = if path == "/resume" { (1, 1) } else { (0, 0) };
        assert_eq!(sessions(&deployment, ALICE).await, left, "{path} {call}");
    }
}

#[tokio::test]
async fn a_termination_whose_record_could_not_be_removed_is_one_all_the_same() {
    let deployment = online().await;
    let session = started(&deployment, ALICE, "home").await;
    deployment.faults.set("DeleteItem", Fault::Denied);

    let answer = terminate(&deployment, ALICE, &session).await;

    assert_eq!(answer.status, 200, "{answer:?}");
    assert_eq!(sessions(&deployment, ALICE).await, (0, 1));
    // The record goes when the session is next asked about.
    deployment.faults.clear();
    let answer = resume(&deployment, ALICE, &session).await;
    assert_eq!(answer.body["error"], "no_such_session", "{answer:?}");
    assert_eq!(sessions(&deployment, ALICE).await, (0, 0));
}

#[tokio::test]
async fn a_resume_or_termination_that_is_not_asked_for_as_one_is_refused_with_the_reason() {
    let deployment = Deployment::new().await;
    for (body, reason) in [
        ("", "EOF"),
        (r#"["one"]"#, "expected a map"),
        ("{}", "`session`"),
        (r#"{"session":1}"#, "expected a string"),
        (
            &json!({"session": "one", "more": "a".repeat(5000)}).to_string(),
            "4096 bytes",
        ),
    ] {
        for path in ["/resume", "/terminate"] {
            let event = event(ALICE, "POST", path, body);
            let answer = deployment.event(&event).await;
            assert_eq!(answer.status, 400, "{body:.40} {answer:?}");
            assert_eq!(answer.body["error"], "invalid_request");
            let message = answer.body["message"].as_str().unwrap();
            assert!(message.contains(reason), "{body:.40} {message}");
        }
    }
}

/// The calls to AWS that a start makes, in their order but for the first two, which are made
/// at the same time, and the three after, which are too. The counts of a start are two
/// calls of one name, one of the owner's and one of the deployment's.
const CALLS: [&str; 7] = [
    "Query",
    "GetPublicKey",
    "Sign",
    "PutItem",
    "UpdateItem ADD",
    "StartSession",
    "UpdateItem SET",
];

/// A deployment with a tunnel of Alice's that can be started.
async fn online() -> Deployment {
    let deployment = Deployment::new().await;
    let node = deployment.node().await;
    deployment.reported(ALICE, "home", &node).await;
    deployment
}

#[tokio::test]
async fn a_start_that_aws_refuses_tells_the_caller_nothing_of_it_and_leaves_no_session() {
    for call in CALLS {
        let deployment = online().await;
        deployment.faults.set(call, Fault::Refused);

        let answer = start(&deployment, ALICE, &request("home", "web")).await;

        assert_eq!(answer.status, 503, "{call} {answer:?}");
        assert_eq!(answer.body["error"], "unavailable");
        let told = answer.body.to_string();
        let operation = call.split(' ').next().unwrap();
        for internal in SECRET.split(", ").chain([operation, "Exception"]) {
            assert!(!told.contains(internal), "{call} {told}");
        }
        deployment.faults.clear();
        assert_eq!(sessions(&deployment, ALICE).await, (0, 0), "{call}");
        let answer = start(&deployment, ALICE, &request("home", "web")).await;
        assert_eq!(answer.status, 201, "{call} {answer:?}");
    }
}

#[tokio::test]
async fn a_start_whose_answers_are_all_lost_leaves_no_session() {
    // AWS's answer to the start itself is another matter, below.
    for call in CALLS.into_iter().filter(|call| *call != "StartSession") {
        let deployment = online().await;
        deployment.faults.set(call, Fault::Lost);

        let answer = start(&deployment, ALICE, &request("home", "web")).await;

        assert_eq!(answer.status, 503, "{call} {answer:?}");
        deployment.faults.clear();
        assert_eq!(sessions(&deployment, ALICE).await, (0, 0), "{call}");
    }
}

#[tokio::test]
async fn a_call_made_again_because_its_answer_was_lost_starts_no_second_session() {
    for call in CALLS.into_iter().filter(|call| *call != "StartSession") {
        let deployment = online().await;
        deployment.faults.set(call, Fault::LostOnce);

        let answer = start(&deployment, ALICE, &request("home", "web")).await;

        assert_eq!(answer.status, 201, "{call} {answer:?}");
        assert_eq!(sessions(&deployment, ALICE).await, (1, 1), "{call}");
    }
}

/// Were it made again, there would be two, and each is paid for.
#[tokio::test]
async fn a_start_whose_answer_from_aws_is_lost_is_not_made_again_and_stays_recorded() {
    for fault in [Fault::LostOnce, Fault::NoAnswer] {
        let deployment = online().await;
        deployment.faults.set("StartSession", fault);

        let answer = start(&deployment, ALICE, &request("home", "web")).await;

        assert_eq!(answer.status, 503, "{answer:?}");
        assert_eq!(answer.body["error"], "unavailable");
        assert_eq!(sessions(&deployment, ALICE).await, (1, 1), "{fault:?}");
        // The record says that nobody knows, and which of AWS's it would be.
        let record = deployment.session_records(ALICE).await.remove(0);
        assert_eq!(record.aws_id(), None);
        let session = deployment.active_sessions().await.remove(0);
        assert_eq!(session.reason(), Some(record.id.as_str()));
        assert_eq!(session.target(), Some(&*record.node));
        // It goes in a day, when nobody learns of it.
        let Kept::Until(until) = record.kept else {
            panic!("{record:?}");
        };
        let stays = until - record.started;
        assert_eq!(stays, 24 * 60 * 60);
    }
}

/// Drops a call to the broker, as when its process ends, once AWS was asked to start.
#[tokio::test]
async fn a_broker_that_stops_midway_leaves_no_session_without_a_record() {
    let deployment = online().await;
    deployment.faults.set("StartSession", Fault::NoAnswer);
    let request = request("home", "web");
    tokio::select! {
        answer = start(&deployment, ALICE, &request) => panic!("{answer:?}"),
        () = deployment.faults.reached() => {}
    }

    assert_eq!(sessions(&deployment, ALICE).await, (1, 1));
}

/// It is the last of its calls, and fails after another has.
#[tokio::test]
async fn a_session_that_could_not_be_ended_keeps_its_record() {
    let deployment = online().await;
    deployment.faults.set("UpdateItem SET", Fault::Refused);
    deployment.faults.set("TerminateSession", Fault::Refused);

    let answer = start(&deployment, ALICE, &request("home", "web")).await;

    assert_eq!(answer.status, 503, "{answer:?}");
    assert_eq!(sessions(&deployment, ALICE).await, (1, 1));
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
