//! The types as each side of a call uses them.

use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use serde_json::json;
use zae_tunnel_types::{
    Mapping, NotACode, NotAName, Owner, RegistrationCode, Tunnel, TunnelId, TunnelName,
    TunnelRecord,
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
        node_id: None,
        mappings: Vec::new(),
    };
    let item = json!({
        "pk": "owner#user:11111111-2222-3333-4444-555555555555",
        "sk": "tunnel#home",
        "id": "5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11",
        "name": "home",
        "code_expires": 1_796_273_671,
        "mappings": [],
    });
    assert_eq!(serde_json::to_value(&record).unwrap(), item);
    assert_eq!(
        serde_json::from_value::<TunnelRecord>(item).unwrap(),
        record
    );
}
