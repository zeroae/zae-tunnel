//! The types as each side of a call uses them.

use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use zae_tunnel_types::{
    CountedCode, Kept, Mapping, NotACode, NotAName, Owner, Protocol, PublicKey, RegistrationCode,
    Reported, SessionId, SessionRecord, SessionRequest, StartedSession, Target, Tunnel, TunnelId,
    TunnelName, TunnelRecord, TunnelReport,
};

#[test]
fn a_tunnels_name_is_a_label_of_a_domain_name_in_lower_case() {
    let longest = "a".repeat(63);
    for name in ["a", "7", "home", "my-desk-2", &longest] {
        assert_eq!(name.parse::<TunnelName>().unwrap().as_str(), name);
    }

    let too_long = "a".repeat(64);
    for name in [
        "", "Home", "my desk", "my_desk", "my.desk", "a/b", "a#b", "-home", "home-", "my--desk",
        "café", "home\n", &too_long,
    ] {
        assert_eq!(name.parse::<TunnelName>(), Err(NotAName), "{name:?}");
    }
}

fn code() -> RegistrationCode {
    RegistrationCode {
        broker: "https://broker.example".into(),
        region: "us-east-1".into(),
        tunnel: TunnelId::new("5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11"),
        name: "home".parse().unwrap(),
        activation_id: "9bb6b5c9-afcd-4bad-8683-51f7e536cc72".into(),
        activation_code: "ljR+Nz1ZCeVwE3EAU2Gn".into(),
    }
}

#[test]
fn a_registration_code_is_one_word_that_the_box_reads_back() {
    let written = code().secret();

    let allowed = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    assert!(written.chars().all(allowed), "{written}");
    assert_eq!(written.parse(), Ok(code()));
    // As a person may paste it.
    assert_eq!(format!(" {written}\n").parse(), Ok(code()));
}

/// The format is what a box of another release reads.
#[test]
fn a_registration_code_is_its_prefix_and_json_in_base64url() {
    let json = r#"{"broker":"https://broker.example","region":"us-east-1","tunnel":"5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11","name":"home","activation_id":"9bb6b5c9-afcd-4bad-8683-51f7e536cc72","activation_code":"ljR+Nz1ZCeVwE3EAU2Gn"}"#;
    let encode = |json: &str| format!("zt1_{}", BASE64_URL_SAFE_NO_PAD.encode(json));
    assert_eq!(code().secret(), encode(json));

    // A later release may say more.
    let more = json.replace("{", r#"{"more":1,"#);
    assert_eq!(encode(&more).parse(), Ok(code()));
    for not_a_code in [
        "",
        "zt1_",
        "ljR+Nz1ZCeVwE3EAU2Gn",
        &encode(json).replace("zt1_", "zt2_"),
        &encode(json)[..40],
        &encode(&json.replace("home", "Home")),
    ] {
        let error = not_a_code.parse::<RegistrationCode>().unwrap_err();
        assert_eq!(error, NotACode, "{not_a_code}");
    }
}

#[test]
fn a_registration_code_is_not_in_what_a_program_prints_to_debug() {
    let printed = format!("{:?}", code());
    assert!(printed.contains("home"), "{printed}");
    assert!(!printed.contains("ljR+Nz1ZCeVwE3EAU2Gn"), "{printed}");
}

#[test]
fn a_tunnel_is_listed_as_json_that_an_older_release_still_reads() {
    let waiting: Tunnel = serde_json::from_value(json!({
        "name": "home",
        "code_expires_in": 540,
        "mappings": [],
        "a_member_of_a_later_release": true,
    }))
    .unwrap();
    assert_eq!(waiting.name.as_str(), "home");
    assert_eq!(waiting.code_expires_in, Some(540));

    let registered = Tunnel {
        name: "desk".parse().unwrap(),
        code_expires_in: None,
        mappings: vec![Mapping {
            name: "web".into(),
            host: "127.0.0.1".into(),
            port: 8080,
        }],
    };
    assert_eq!(
        serde_json::to_value(&registered).unwrap(),
        json!({
            "name": "desk",
            "mappings": [{"name": "web", "host": "127.0.0.1", "port": 8080}],
        }),
    );
}

#[test]
fn a_report_and_its_answer_are_json_that_grows() {
    let json = json!({
        "tunnel": "5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11",
        "public_key": {
            "kty": "OKP",
            "crv": "X25519",
            "x": "3p7bfXt9wbTTW2HC7OQ1Nz-DQ8hbeGdNrfx-FG-IK08",
        },
        "protocols": ["Noise_IK_25519_ChaChaPoly_SHA256", "of-a-later-release"],
    });
    let mut later = json.clone();
    later["a_member_of_a_later_release"] = json!(true);
    let report: TunnelReport = serde_json::from_value(later).unwrap();
    assert_eq!(report.protocols[0], Protocol::NoiseIk);
    assert_eq!(serde_json::to_value(&report).unwrap(), json);

    let json = json!({"lowest_agent_version": "0.1.0"});
    let answer = json!({"lowest_agent_version": "0.1.0", "more": 1});
    let answer: Reported = serde_json::from_value(answer).unwrap();
    assert_eq!(serde_json::to_value(&answer).unwrap(), json);
}

/// A change here strands what a table holds.
#[test]
fn a_tunnels_record_is_under_its_owner_and_its_name() {
    let owner = Owner::user("11111111-2222-3333-4444-555555555555");
    let record = TunnelRecord {
        key: TunnelRecord::key(&owner, &"home".parse().unwrap()),
        id: TunnelId::new("5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11"),
        name: "home".parse().unwrap(),
        code_expires: 1_796_273_671,
        activation_id: None,
        kept: Kept::Until(1_796_360_071),
        mappings: Vec::new(),
        public_key: None,
        protocols: Vec::new(),
    };
    let item = json!({
        "pk": "owner#user:11111111-2222-3333-4444-555555555555",
        "sk": "tunnel#home",
        "id": "5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11",
        "name": "home",
        "code_expires": 1_796_273_671,
        "kept": 1_796_360_071,
        "mappings": [],
    });
    assert_eq!(serde_json::to_value(&record).unwrap(), item);
    assert_eq!(
        serde_json::from_value::<TunnelRecord>(item).unwrap(),
        record
    );
}

/// DynamoDB removes an item by the number in `kept`, and by nothing else.
#[test]
fn a_tunnels_record_holds_a_time_to_go_or_the_node_that_keeps_it_and_never_both() {
    let item = |kept: Value| {
        serde_json::from_value::<TunnelRecord>(json!({
            "pk": "owner#user:1",
            "sk": "tunnel#home",
            "id": "5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11",
            "name": "home",
            "code_expires": 1_796_273_671,
            "kept": kept,
            "mappings": [],
        }))
    };
    let waiting = item(json!(1_796_360_071)).unwrap();
    assert_eq!(waiting.kept, Kept::Until(1_796_360_071));
    assert_eq!(waiting.node_id(), None);

    let registered = item(json!("mi-0123456789abcdef0")).unwrap();
    assert_eq!(registered.node_id(), Some("mi-0123456789abcdef0"));
    let written = serde_json::to_value(&registered).unwrap();
    assert_eq!(written["kept"], "mi-0123456789abcdef0");
    // An item that says neither is none of ours, so nobody leaves it out.
    assert!(item(Value::Null).is_err());
}

#[test]
fn an_owners_codes_are_counted_under_the_owner_and_are_not_a_tunnel() {
    let owner = Owner::user("11111111-2222-3333-4444-555555555555");
    let key = CountedCode::key(&owner);
    assert_eq!(key.pk, TunnelRecord::partition(&owner));
    assert_eq!(key.sk, "codes");
    assert!(!key.sk.starts_with(TunnelRecord::PREFIX));

    let code = CountedCode {
        expires: 1_796_273_671,
        tunnel: TunnelId::new("5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11"),
    };
    let text = "1796273671#5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11";
    assert_eq!(code.to_string(), text);
    assert_eq!(CountedCode::read(text), Some(code));
    for other in ["", "1796273671", "soon#5b0e8f0a"] {
        assert_eq!(CountedCode::read(other), None, "{other}");
    }
}

/// A key as a JWK has it (RFC 8037), and its bytes.
const X: &str = "3p7bfXt9wbTTW2HC7OQ1Nz-DQ8hbeGdNrfx-FG-IK08";

fn jwk() -> Value {
    json!({"kty": "OKP", "crv": "X25519", "x": X})
}

fn key() -> PublicKey {
    let bytes = BASE64_URL_SAFE_NO_PAD.decode(X).unwrap();
    PublicKey(bytes.try_into().unwrap())
}

/// Its agent reports both, so a record before the report has neither.
#[test]
fn a_tunnels_record_has_the_key_and_the_protocols_that_its_agent_reported() {
    let mut item = json!({
        "pk": "owner#user:1",
        "sk": "tunnel#home",
        "id": "5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11",
        "name": "home",
        "code_expires": 1_796_273_671,
        "kept": "mi-0123456789abcdef0",
        "mappings": [],
    });
    let before: TunnelRecord = serde_json::from_value(item.clone()).unwrap();
    assert_eq!(before.public_key, None);
    assert_eq!(before.protocols, []);
    assert_eq!(serde_json::to_value(&before).unwrap(), item);

    item["public_key"] = jwk();
    item["protocols"] = json!(["Noise_IK_25519_ChaChaPoly_SHA256", "of-a-later-release"]);
    let after: TunnelRecord = serde_json::from_value(item.clone()).unwrap();
    assert_eq!(after.public_key, Some(key()));
    let later = Protocol::Unknown("of-a-later-release".into());
    assert_eq!(after.protocols, [Protocol::NoiseIk, later]);
    assert_eq!(serde_json::to_value(&after).unwrap(), item);
}

/// A change here strands what a table holds.
#[test]
fn a_sessions_record_is_under_its_owner_and_is_not_a_tunnel() {
    let owner = Owner::user("11111111-2222-3333-4444-555555555555");
    let id = SessionId::new("8a1c2d3e-4a55-4a7c-9a53-2c1f1f0b7d11");
    let mut record = SessionRecord {
        key: SessionRecord::key(&owner, &id),
        id,
        tunnel: TunnelId::new("5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11"),
        name: "home".parse().unwrap(),
        node: "mi-0123456789abcdef0".into(),
        client_key: key(),
        protocol: Protocol::NoiseIk,
        started: 1_796_273_671,
        kept: Kept::Until(1_796_360_071),
    };
    assert_eq!(record.key.pk, TunnelRecord::partition(&owner));
    assert!(record.key.sk.starts_with(SessionRecord::PREFIX));
    assert!(!record.key.sk.starts_with(TunnelRecord::PREFIX));
    let mut item = json!({
        "pk": "owner#user:11111111-2222-3333-4444-555555555555",
        "sk": "session#8a1c2d3e-4a55-4a7c-9a53-2c1f1f0b7d11",
        "id": "8a1c2d3e-4a55-4a7c-9a53-2c1f1f0b7d11",
        "tunnel": "5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11",
        "name": "home",
        "node": "mi-0123456789abcdef0",
        "client_key": jwk(),
        "protocol": "Noise_IK_25519_ChaChaPoly_SHA256",
        "started": 1_796_273_671,
        "kept": 1_796_360_071,
    });
    assert_eq!(serde_json::to_value(&record).unwrap(), item);
    // Nobody knows yet whether AWS started it.
    assert_eq!(record.aws_id(), None);

    record.kept = Kept::For("zae-tunnel-test-broker-0a1b2c3d".into());
    item["kept"] = json!("zae-tunnel-test-broker-0a1b2c3d");
    assert_eq!(serde_json::to_value(&record).unwrap(), item);
    assert_eq!(record.aws_id(), Some("zae-tunnel-test-broker-0a1b2c3d"));
    assert_eq!(
        serde_json::from_value::<SessionRecord>(item).unwrap(),
        record
    );
}

#[test]
fn a_session_is_asked_for_with_a_key_of_the_clients_and_what_it_speaks() {
    let request: SessionRequest = serde_json::from_value(json!({
        "tunnel": "home",
        "mapping": "web",
        "client_key": jwk(),
        "protocols": ["Noise_IK_25519_ChaChaPoly_SHA256"],
        "a_member_of_a_later_release": true,
    }))
    .unwrap();
    assert_eq!(request.target.tunnel.as_str(), "home");
    assert_eq!(request.target.mapping, "web");
    assert_eq!(request.client_key, key());
    assert_eq!(request.protocols, [Protocol::NoiseIk]);

    let target: Target =
        serde_json::from_value(json!({"tunnel": "home", "mapping": "web"})).unwrap();
    assert_eq!(request.target, target);
    assert!(serde_json::from_value::<Target>(json!({"tunnel": "Home", "mapping": "web"})).is_err());
}

#[test]
fn a_started_session_is_json_whose_secrets_are_in_no_debug_print() {
    let json = json!({
        "session": "8a1c2d3e-4a55-4a7c-9a53-2c1f1f0b7d11",
        "stream_url": "wss://ssmmessages.us-east-1.amazonaws.com/v1/data-channel/a-session",
        "token": "a-token",
        "grant": "a.signed.grant",
        "tunnel_key": jwk(),
    });
    let started: StartedSession = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(started.tunnel_key, key());
    assert_eq!(serde_json::to_value(&started).unwrap(), json);

    let printed = format!("{started:?}");
    assert!(printed.contains("8a1c2d3e"), "{printed}");
    for secret in ["a-token", "a.signed.grant", "wss://"] {
        assert!(!printed.contains(secret), "{printed}");
    }
}
