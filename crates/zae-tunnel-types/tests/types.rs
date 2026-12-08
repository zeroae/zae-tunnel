//! The types as each side of a call uses them.

use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use zae_tunnel_types::{
    CountedCode, Entra, FurtherGrant, GrantRequest, Host, Kept, KnownSession, LocalTarget,
    NotACode, NotAHost, NotAName, NotAServiceName, NotATarget, Owner, Protocol, PublicKey,
    RegistrationCode, Reported, ResumedSession, Service, ServiceName, Services, ServicesError,
    SessionId, SessionRecord, SessionRequest, StartedSession, Target, Tunnel, TunnelId, TunnelName,
    TunnelRecord, TunnelReport,
};

#[test]
fn a_report_is_dated_after_the_one_before_it_unless_that_was_dated_by_a_wrong_clock() {
    let noon = 1_796_299_200_000;
    let minutes = |count: u64| count * 60_000;
    assert_eq!(TunnelReport::date(None, noon), noon);
    assert_eq!(TunnelReport::date(Some(noon - 5), noon), noon);
    // The clock stands, or was set back a little.
    assert_eq!(TunnelReport::date(Some(noon), noon), noon + 1);
    let a_little = noon + minutes(10);
    assert_eq!(TunnelReport::date(Some(a_little), noon), a_little + 1);
    // It was far ahead and is set right: the broker took nothing of then.
    assert_eq!(TunnelReport::date(Some(noon + minutes(16)), noon), noon);
    assert_eq!(TunnelReport::date(Some(u64::MAX), noon), noon);
}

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
        addresses: Vec::new(),
    }
}

#[test]
fn a_registration_code_is_one_word_that_the_device_reads_back() {
    let written = code().secret();

    let allowed = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    assert!(written.chars().all(allowed), "{written}");
    assert_eq!(written.parse(), Ok(code()));
    // As a person may paste it.
    assert_eq!(format!(" {written}\n").parse(), Ok(code()));
}

/// The format is what a device of another release reads.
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
        "id": "id-of-home",
        "name": "home",
        "code_expires_in": 540,
        "services": [],
        "a_member_of_a_later_release": true,
    }))
    .unwrap();
    assert_eq!(waiting.name.as_str(), "home");
    assert_eq!(waiting.code_expires_in, Some(540));

    let registered = Tunnel {
        id: TunnelId::new("id-of-desk"),
        name: "desk".parse().unwrap(),
        code_expires_in: None,
        online: Some(true),
        services: services(&[("web", "8080")]),
        asked: Vec::new(),
    };
    assert_eq!(
        serde_json::to_value(&registered).unwrap(),
        json!({
            "id": "id-of-desk",
            "name": "desk",
            "online": true,
            "services": [{"name": "web", "host": "127.0.0.1", "port": 8080}],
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
        "services": [{"name": "web", "host": "127.0.0.1", "port": 8080}],
        "sent": 1_796_273_671_000_u64,
    });
    let mut later = json.clone();
    later["a_member_of_a_later_release"] = json!(true);
    let report: TunnelReport = serde_json::from_value(later).unwrap();
    assert_eq!(report.protocols[0], Protocol::NoiseIk);
    assert_eq!(report.services, services(&[("web", "8080")]));
    assert_eq!(serde_json::to_value(&report).unwrap(), json);
    // What the broker takes is the whole list, and one that breaks a rule is none.
    for wrong in wrong_services() {
        let mut report = json.clone();
        report["services"] = json!([wrong]);
        assert!(serde_json::from_value::<TunnelReport>(report).is_err());
    }

    let json = json!({
        "lowest_agent_version": "0.1.0",
        "addresses": ["https://broker.example", "https://abcde12345.execute-api.us-east-1.amazonaws.com"],
    });
    let mut answer = json.clone();
    answer["more"] = json!(1);
    let answer: Reported = serde_json::from_value(answer).unwrap();
    assert_eq!(serde_json::to_value(&answer).unwrap(), json);
    // A broker's first releases named no addresses.
    let earlier = json!({"lowest_agent_version": "0.1.0"});
    let earlier: Reported = serde_json::from_value(earlier).unwrap();
    assert!(earlier.addresses.is_empty());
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
        services: Services::default(),
        public_key: None,
        reported: None,
        protocols: Vec::new(),
        removed: false,
        asked: Vec::new(),
        asked_version: 0,
    };
    let item = json!({
        "pk": "owner#user:11111111-2222-3333-4444-555555555555",
        "sk": "tunnel#home",
        "id": "5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11",
        "name": "home",
        "code_expires": 1_796_273_671,
        "kept": 1_796_360_071,
        "services": [],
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
            "services": [],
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
        "services": [],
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
        "service": "web",
        "client_key": jwk(),
        "protocols": ["Noise_IK_25519_ChaChaPoly_SHA256"],
        "a_member_of_a_later_release": true,
    }))
    .unwrap();
    assert_eq!(request.target.tunnel.as_str(), "home");
    assert_eq!(request.target.service.as_str(), "web");
    assert_eq!(request.client_key, key());
    assert_eq!(request.protocols, [Protocol::NoiseIk]);

    let target: Target =
        serde_json::from_value(json!({"tunnel": "home", "service": "web"})).unwrap();
    assert_eq!(request.target, target);
    assert!(serde_json::from_value::<Target>(json!({"tunnel": "Home", "service": "web"})).is_err());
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

#[test]
fn a_further_grant_is_asked_for_by_session_and_service_and_is_in_no_debug_print() {
    let json = json!({"session": "8a1c2d3e-4a55-4a7c-9a53-2c1f1f0b7d11", "service": "ssh"});
    let request: GrantRequest = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(request.service.as_str(), "ssh");
    assert_eq!(serde_json::to_value(&request).unwrap(), json);
    let another = json!({"session": "8a1c2d3e", "service": "No Name"});
    assert!(serde_json::from_value::<GrantRequest>(another).is_err());

    let json = json!({"grant": "a.signed.grant"});
    let grant: FurtherGrant = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(serde_json::to_value(&grant).unwrap(), json);
    assert!(!format!("{grant:?}").contains("a.signed.grant"));
}

#[test]
fn what_opens_a_resumed_session_is_in_no_debug_print() {
    let json = json!({"session": "8a1c2d3e-4a55-4a7c-9a53-2c1f1f0b7d11"});
    let request: KnownSession = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(serde_json::to_value(&request).unwrap(), json);

    let json = json!({"stream_url": "wss://example.com/stream", "token": "a-token"});
    let resumed: ResumedSession = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(serde_json::to_value(&resumed).unwrap(), json);
    let printed = format!("{resumed:?}");
    for secret in ["a-token", "wss://"] {
        assert!(!printed.contains(secret), "{printed}");
    }
}

fn service(name: &str, target: &str) -> Service {
    Service::new(name.parse().unwrap(), target.parse().unwrap())
}

fn services(all: &[(&str, &str)]) -> Services {
    let all: Vec<_> = all.iter().map(|(name, at)| service(name, at)).collect();
    all.try_into().unwrap()
}

#[test]
fn a_services_name_is_one_word_in_lower_case() {
    let longest = "a".repeat(63);
    for name in ["a", "7", "8080", "web", "my-app-2", &longest] {
        assert_eq!(name.parse::<ServiceName>().unwrap().as_str(), name);
    }

    let too_long = "a".repeat(64);
    for name in [
        "",
        "Web",
        "my app",
        "my_app",
        "my.app",
        "a/b",
        "-web",
        "web-",
        "my--app",
        "café",
        "web\n",
        "\u{1b}[2J",
        &too_long,
    ] {
        assert_eq!(
            name.parse::<ServiceName>(),
            Err(NotAServiceName),
            "{name:?}"
        );
        assert!(serde_json::from_value::<ServiceName>(json!(name)).is_err());
    }
}

#[test]
fn a_host_is_a_name_or_an_address_in_one_form_and_never_a_url() {
    let label = "a".repeat(63);
    let longest = [&*label, &label, &label, &label[..61]].join(".");
    assert_eq!(longest.len(), 253);
    for (text, host) in [
        ("localhost", "localhost"),
        ("LocalHost", "localhost"),
        ("nas.home.arpa", "nas.home.arpa"),
        ("my_db", "my_db"),
        ("3com.example", "3com.example"),
        ("xn--caf-dma.example", "xn--caf-dma.example"),
        ("127.0.0.1", "127.0.0.1"),
        ("::1", "::1"),
        ("2001:DB8:0:0::1", "2001:db8::1"),
        (&longest, &longest),
    ] {
        assert_eq!(text.parse::<Host>().unwrap().as_str(), host, "{text}");
    }

    let long_label = format!("{label}a");
    let too_long = format!("{longest}a");
    for text in [
        "",
        "http://localhost",
        "localhost:80",
        "localhost/",
        "me@localhost",
        "[::1]",
        "fe80::1%eth0",
        ":",
        ".",
        "a..b",
        "host.",
        ".host",
        "-a",
        "a-",
        "a b",
        "café",
        "a\u{1b}[2J",
        "a\n",
        // What systems read as an address, and a person as something else.
        "8080",
        "127.1",
        "0x7f.1",
        "host.0x7f",
        "127.0.0.01",
        "256.0.0.1",
        "1.2.3.4.5",
        &long_label,
        &too_long,
    ] {
        assert_eq!(text.parse::<Host>(), Err(NotAHost), "{text:?}");
        assert!(serde_json::from_value::<Host>(json!(text)).is_err());
    }
}

#[test]
fn a_target_is_a_port_or_a_host_and_a_port() {
    for (text, target) in [
        ("8080", "127.0.0.1:8080"),
        ("127.0.0.1:8080", "127.0.0.1:8080"),
        ("localhost:3000", "localhost:3000"),
        ("192.168.1.10:22", "192.168.1.10:22"),
        ("[::1]:8080", "[::1]:8080"),
        ("[2001:DB8::1]:65535", "[2001:db8::1]:65535"),
        ("1", "127.0.0.1:1"),
    ] {
        let parsed: LocalTarget = text.parse().unwrap();
        assert_eq!(parsed.to_string(), target, "{text}");
        assert_eq!(parsed.to_string().parse(), Ok(parsed));
    }
    let six: LocalTarget = "[::1]:80".parse().unwrap();
    assert_eq!(six.host.as_str(), "::1");

    for text in [
        "",
        "0",
        "65536",
        "+80",
        "-1",
        " 80",
        "web",
        "localhost",
        "localhost:",
        "localhost:http",
        "localhost:0",
        "localhost:+80",
        ":8080",
        "::1:8080",
        "[::1]",
        "[::1]8080",
        "[127.0.0.1]:80",
        "[localhost]:80",
        "http://localhost:8080",
        "localhost:8080/",
        "me@localhost:22",
        "127.1:80",
    ] {
        assert_eq!(text.parse::<LocalTarget>(), Err(NotATarget), "{text:?}");
    }
}

#[test]
fn services_are_added_changed_and_removed_by_name() {
    let mut all = Services::default();
    assert!(all.is_empty());

    all.add(service("web", "8080")).unwrap();
    all.add(service("ssh", "22")).unwrap();
    let taken = all.add(service("web", "9090"));
    assert_eq!(taken, Err(ServicesError::Taken(service("web", "8080"))));
    let before = all.change(service("web", "[::1]:9090")).unwrap();
    assert_eq!(before.to_string(), "127.0.0.1:8080");
    let nobody: ServiceName = "nobody".parse().unwrap();
    let missing = Err(ServicesError::Missing(nobody.clone()));
    assert_eq!(all.change(service("nobody", "1")), missing);
    assert_eq!(all.remove(&nobody), missing);

    // By name, however they came.
    let all_of_it = services(&[("ssh", "22"), ("web", "[::1]:9090")]);
    assert_eq!(all, all_of_it);
    let listed: Vec<_> = all.iter().map(|it| it.to_string()).collect();
    assert_eq!(listed, ["ssh  127.0.0.1:22", "web  [::1]:9090"]);
    assert_eq!(all.names(), ["ssh".to_owned(), "web".to_owned()].into());
    assert_eq!(all.target("web").unwrap().to_string(), "[::1]:9090");
    for none in ["nobody", "", "WEB", "\u{0}"] {
        assert_eq!(all.target(none), None, "{none:?}");
    }

    let removed = all.remove(&"web".parse().unwrap()).unwrap();
    assert_eq!(removed.to_string(), "[::1]:9090");
    assert_eq!(all, services(&[("ssh", "22")]));
}

#[test]
fn a_tunnel_has_a_service_of_a_name_once_and_at_most_so_many() {
    let many = |count: u16| {
        let all = (1..=count).map(|it| service(&format!("m{it}"), &it.to_string()));
        all.collect::<Vec<_>>()
    };
    let mut most: Services = many(64).try_into().unwrap();
    assert_eq!(most.len(), 64);
    assert_eq!(most.add(service("one-more", "1")), Err(ServicesError::Full));
    assert_eq!(Services::try_from(many(65)), Err(ServicesError::Full));
    // One that is there can still be changed.
    most.change(service("m1", "9999")).unwrap();

    let twice = vec![service("web", "1"), service("web", "2")];
    let taken = ServicesError::Taken(service("web", "1"));
    assert_eq!(Services::try_from(twice), Err(taken));
}

#[test]
fn services_are_a_json_array_that_grows_and_what_breaks_a_rule_is_refused() {
    let json = json!([
        {"name": "ssh", "host": "nas", "port": 22},
        {"name": "web", "host": "::1", "port": 8080},
    ]);
    let all = services(&[("web", "[::1]:8080"), ("ssh", "nas:22")]);
    assert_eq!(serde_json::to_value(&all).unwrap(), json);
    let mut later = json.clone();
    later[0]["a_member_of_a_later_release"] = json!(true);
    assert_eq!(serde_json::from_value::<Services>(later).unwrap(), all);

    for wrong in wrong_services() {
        let wrong = json!([{"name": "ssh", "host": "nas", "port": 22}, wrong]);
        let read = serde_json::from_value::<Services>(wrong.clone());
        assert!(read.is_err(), "{wrong}");
    }
    let twice = json!([json[0], json[0]]);
    assert!(serde_json::from_value::<Services>(twice).is_err());
}

/// What is no service of this release.
fn wrong_services() -> Vec<Value> {
    let with = |member: &str, value: Value| {
        let mut service = json!({"name": "web", "host": "127.0.0.1", "port": 8080});
        service[member] = value;
        service
    };
    vec![
        with("name", json!("No Name")),
        with("name", json!("a".repeat(300_000))),
        with("name", Value::Null),
        with("host", json!("http://localhost/")),
        with("host", json!("a\u{1b}[2J")),
        with("port", json!(0)),
        with("port", json!(65_536)),
        with("port", json!("8080")),
        json!({"name": "web"}),
        json!("web"),
        Value::Null,
    ]
}

/// The copy is for display and lookup, and one that is odd hides nothing beside it.
#[test]
fn a_copy_of_a_tunnels_services_is_read_without_what_is_no_service() {
    let mut copy = vec![json!({"name": "ssh", "host": "nas", "port": 22})];
    copy.extend(wrong_services());
    copy.push(json!({"name": "ssh", "host": "another", "port": 1}));
    copy.push(json!({"name": "web", "host": "::1", "port": 8080}));
    let good = services(&[("ssh", "nas:22"), ("web", "[::1]:8080")]);

    let listed = json!({"id": "id-of-home", "name": "home", "services": copy});
    let tunnel: Tunnel = serde_json::from_value(listed).unwrap();
    assert_eq!(tunnel.services, good);

    let record: TunnelRecord = serde_json::from_value(json!({
        "pk": "owner#user:1",
        "sk": "tunnel#home",
        "id": "5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11",
        "name": "home",
        "code_expires": 1_796_273_671,
        "kept": "mi-0123456789abcdef0",
        "services": copy,
    }))
    .unwrap();
    assert_eq!(record.services, good);
    assert!(record.has(&"web".parse().unwrap()));
    assert!(!record.has(&"nobody".parse().unwrap()));
}

/// A change or an answer of a later release is none to this one, and stops nobody from
/// reading the rest: neither the agent's report nor the owner's listing.
#[test]
fn a_change_or_an_answer_of_a_later_release_is_skipped_where_changes_are_read() {
    let asked = json!([
        {"id": "a", "change": "rename", "name": "web", "to": "www"},
        {"id": "b", "change": "add", "name": "api", "host": "127.0.0.1", "port": 3000,
         "answer": {"outcome": "deferred"}},
        {"id": "c", "change": "remove", "name": "web"},
    ]);

    let answer: Reported = serde_json::from_value(json!({
        "lowest_agent_version": "0.1.0",
        "asked": asked,
    }))
    .unwrap();
    let tunnel: Tunnel = serde_json::from_value(json!({
        "id": "id-of-home",
        "name": "home",
        "services": [],
        "asked": asked,
    }))
    .unwrap();

    let ids = |asked: &[zae_tunnel_types::Asked]| {
        asked.iter().map(|it| it.id.clone()).collect::<Vec<_>>()
    };
    assert_eq!(ids(&answer.asked), ["c"]);
    assert_eq!(ids(&tunnel.asked), ["c"]);
}

#[test]
fn permissions_for_custom_domains_and_long_aliases_match_the_construct() {
    assert_eq!(
        Entra::permission("https://tunnel.zeroae.com"),
        "broker.tunnel.zeroae.com"
    );
    let at_limit = format!("{}.example", "a".repeat(49));
    assert_eq!(
        Entra::permission(&format!("https://{at_limit}")),
        format!("broker.{at_limit}")
    );
    let over_limit = format!("https://a{at_limit}");
    assert_eq!(
        Entra::permission(&over_limit),
        "broker_X06IJTPJ8h2IkV9IPTFqqXJ8iYX6cZW8QoKlk-2Spe4"
    );
    let origin = format!(
        "https://{}.{}.example",
        "long".repeat(15),
        "alias".repeat(11)
    );
    assert_eq!(
        Entra::permission(&origin),
        "broker_368JP6rLxfNk_8JzYxWmDjSVvJ4OecwEE7XQdqX7z94"
    );
}
