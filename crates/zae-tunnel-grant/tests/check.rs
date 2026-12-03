//! A grant is checked against the broker's keys.

use data_encoding::{BASE64URL_NOPAD, HEXLOWER};
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use serde_json::{Value, json};
use zae_tunnel_grant::{Fault, Grant, GrantKey, Keys, Protocol, PublicKey};

/// Grants that PyJWT 2.10.1 signed, with a key whose private half is the bytes 1
/// to 32. KMS gives either form of a signature, and these are one of each.
const LOW: &str = concat!(
    "eyJhbGciOiJFUzI1NiIsImtpZCI6ImtleS0xIiwidHlwIjoiSldUIn0",
    ".eyJhdWQiOiJ0dW5uZWwtMSIsIm1hcHBpbmciOiJ3ZWIiLCJzdWIiOiJvd25lci0xIiwiY25mIjp7Imp3ayI6",
    "eyJrdHkiOiJPS1AiLCJjcnYiOiJYMjU1MTkiLCJ4IjoiM3A3YmZYdDl3YlRUVzJIQzdPUTFOei1EUThoYmVHZE5y",
    "ZngtRkctSUswOCJ9fSwicHJvdG9jb2wiOiJOb2lzZV9JS18yNTUxOV9DaGFDaGFQb2x5X1NIQTI1NiIsImV4cCI6",
    "MTc2NDYzNzIwMH0",
    ".nAodLcfn-5AKgpswy6bRHjvhoUszETy7M3w7M6KCFUp-SN4LWvknfgiwqv7Ir2RwJiborAC-B4Bc8KdNoR3AHw",
);
const HIGH: &str = concat!(
    "eyJhbGciOiJFUzI1NiIsImtpZCI6ImtleS0xIiwidHlwIjoiSldUIn0",
    ".eyJhdWQiOiJ0dW5uZWwtMSIsIm1hcHBpbmciOiJ3ZWIiLCJzdWIiOiJvd25lci0xIiwiY25mIjp7Imp3ayI6",
    "eyJrdHkiOiJPS1AiLCJjcnYiOiJYMjU1MTkiLCJ4IjoiM3A3YmZYdDl3YlRUVzJIQzdPUTFOei1EUThoYmVHZE5y",
    "ZngtRkctSUswOCJ9fSwicHJvdG9jb2wiOiJOb2lzZV9JS18yNTUxOV9DaGFDaGFQb2x5X1NIQTI1NiIsImV4cCI6",
    "MTc2NDYzNzIwMH0",
    ".RyihIQW50TbQuE3aDfB_O2juYs1L4LRcMtsOBUvIy4_4ZdkPSATpVj1L6dPPAwZ2KiiT5II7M0YoBVOIq8TYCQ",
);

/// The public half of that key, as the broker serves it.
fn jwk() -> Value {
    json!({
        "kty": "EC",
        "crv": "P-256",
        "kid": "key-1",
        "use": "sig",
        "alg": "ES256",
        "x": "UVw9brnjlrkE0_7Kf1T9zQzB6Ze_N13KUVrQpsO0A18",
        "y": "RTa-OlDzGPv5pUdZAqIhUCvvDVfgjFOyzApW8X2fk1Q",
    })
}

fn keys(keys: &[Value]) -> Keys {
    let json = json!({ "keys": keys }).to_string();
    Keys::read(json.as_bytes()).unwrap()
}

fn grant() -> Grant {
    let key = "de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f";
    let key = HEXLOWER.decode(key.as_bytes()).unwrap();
    Grant {
        tunnel: "tunnel-1".into(),
        mapping: "web".into(),
        owner: "owner-1".into(),
        client_key: PublicKey(key.try_into().unwrap()),
        protocol: Protocol::NoiseIk,
        expires: 1_764_637_200,
    }
}

#[test]
fn a_grant_the_broker_signed_is_read() {
    for signed in [LOW, HIGH] {
        assert_eq!(keys(&[jwk()]).check(signed.as_bytes()), Ok(grant()));
    }
}

#[test]
fn a_key_set_passes_over_the_keys_it_cannot_use() {
    let keys = keys(&[
        json!({ "kty": "RSA", "kid": "key-1", "n": "AQAB", "e": "AQAB" }),
        json!({ "kty": "new", "kid": "key-1" }),
        json!({ "kid": "key-1" }),
        json!("key-1"),
        jwk(),
    ]);
    assert_eq!(keys.check(LOW.as_bytes()), Ok(grant()));
}

/// The broker's key, and one that is not.
fn broker() -> SigningKey {
    let private: Vec<u8> = (1..=32).collect();
    SigningKey::from_slice(&private).unwrap()
}

#[test]
fn a_key_set_is_written_in_its_published_form_and_names_each_key_by_its_thumbprint() {
    let key = |signs: &SigningKey| GrantKey::new(*signs.verifying_key());
    let set: Keys = [key(&broker()), key(&stranger())].into_iter().collect();

    let written = serde_json::to_value(&set).unwrap();

    // RFC 7638's, of the key below, as Python's hashlib has it.
    let id = "6UoWwDCkLjV0J-pQG8c0THxbVhBcpR0AZDift1Yl5DM";
    assert_eq!(key(&broker()).id(), id);
    assert_eq!(written["keys"][0], with(jwk(), "kid", id.into()));
    let keys = written["keys"].as_array().unwrap();
    assert_eq!(keys.len(), 2);
    // Each is told from the other, and nothing but their public halves is there.
    assert_ne!(keys[1]["kid"], keys[0]["kid"]);
    for key in keys {
        let mut members: Vec<_> = key.as_object().unwrap().keys().collect();
        members.sort();
        assert_eq!(members, ["alg", "crv", "kid", "kty", "use", "x", "y"]);
    }

    // Whoever reads it admits what either of them signed, under its own id.
    let read = Keys::read(written.to_string().as_bytes()).unwrap();
    for signs in [broker(), stranger()] {
        let header = with(header(), "kid", key(&signs).id().into());
        let signed = sign(&signs, &header, &claims());
        assert_eq!(read.check(signed.as_bytes()), Ok(grant()));
    }
    let another = with(header(), "kid", id.into());
    let signed = sign(&stranger(), &another, &claims());
    assert_eq!(read.check(signed.as_bytes()), Err(Fault::BadSignature));
}

fn stranger() -> SigningKey {
    SigningKey::from_slice(&[7; 32]).unwrap()
}

fn header() -> Value {
    json!({ "alg": "ES256", "kid": "key-1" })
}

fn claims() -> Value {
    let claims = LOW.split('.').nth(1).unwrap();
    serde_json::from_slice(&BASE64URL_NOPAD.decode(claims.as_bytes()).unwrap()).unwrap()
}

/// A value with one member changed, or added, or left out.
fn with(mut value: Value, member: &str, to: Value) -> Value {
    value[member] = to;
    if value[member].is_null() {
        value.as_object_mut().unwrap().remove(member);
    }
    value
}

fn sign(key: &SigningKey, header: &Value, claims: &Value) -> String {
    let [header, claims] =
        [header, claims].map(|part| BASE64URL_NOPAD.encode(part.to_string().as_bytes()));
    let input = format!("{header}.{claims}");
    let signature: Signature = key.sign(input.as_bytes());
    zae_tunnel_grant::signed(&input, &signature.to_bytes().into())
}

#[track_caller]
fn assert_fault(signed: &str, fault: Fault) {
    let checked = keys(&[jwk()]).check(signed.as_bytes());
    assert_eq!(checked, Err(fault), "{signed}");
}

#[test]
fn a_grant_under_any_other_algorithm_is_malformed() {
    let algorithms = [
        "none", "None", "", "HS256", "ES384", "RS256", "EdDSA", "es256",
    ];
    for algorithm in algorithms {
        let header = with(header(), "alg", json!(algorithm));
        assert_fault(&sign(&broker(), &header, &claims()), Fault::Malformed);
    }
    let header = with(header(), "alg", Value::Null);
    assert_fault(&sign(&broker(), &header, &claims()), Fault::Malformed);
}

#[test]
fn a_grant_with_a_header_that_must_be_understood_is_malformed() {
    let header = with(header(), "crit", json!(["exp"]));
    assert_fault(&sign(&broker(), &header, &claims()), Fault::Malformed);
}

#[test]
fn a_key_for_another_use_or_algorithm_is_not_the_brokers() {
    for (member, value) in [
        ("use", "enc"),
        ("alg", "ES384"),
        ("crv", "P-384"),
        ("kty", "OKP"),
    ] {
        let keys = keys(&[with(jwk(), member, json!(value))]);
        assert_eq!(
            keys.check(LOW.as_bytes()),
            Err(Fault::UnknownKey),
            "{member}"
        );
    }
    for member in ["use", "alg"] {
        let keys = keys(&[with(jwk(), member, Value::Null)]);
        assert_eq!(keys.check(LOW.as_bytes()), Ok(grant()), "{member}");
    }
}

#[test]
fn a_grant_that_another_key_signed_is_refused() {
    let signed = sign(&stranger(), &header(), &claims());
    assert_fault(&signed, Fault::BadSignature);
}

#[test]
fn a_key_that_a_grant_carries_is_never_trusted() {
    let point = stranger().verifying_key().to_sec1_point(false);
    let carried = json!({
        "kty": "EC",
        "crv": "P-256",
        "kid": "key-1",
        "x": BASE64URL_NOPAD.encode(point.x().unwrap()),
        "y": BASE64URL_NOPAD.encode(point.y().unwrap()),
    });
    let header = with(header(), "jwk", carried);
    let signed = sign(&stranger(), &header, &claims());
    assert_fault(&signed, Fault::BadSignature);

    let header = with(header, "kid", json!("key-2"));
    let signed = sign(&stranger(), &header, &claims());
    assert_fault(&signed, Fault::UnknownKey);
}

#[test]
fn a_grant_that_was_altered_or_has_no_signature_is_refused() {
    let [header, claims, signature] = LOW.split('.').collect::<Vec<_>>()[..] else {
        panic!("three parts");
    };
    let other = LOW.replace("eyJhdWQiOiJ0dW5uZWwtMSIs", "eyJhdWQiOiJ0dW5uZWwtMiIs");
    assert_ne!(other, LOW);
    let zero = BASE64URL_NOPAD.encode(&[0; 64]);
    for signed in [
        other,
        format!("{header}.{claims}."),
        format!("{header}.{claims}.{zero}"),
        format!("{header}.{claims}.{}", &signature[4..]),
        format!("{header}.{claims}.{signature}=="),
    ] {
        assert_fault(&signed, Fault::BadSignature);
    }
    for signed in [
        "",
        ".",
        "..",
        &format!("{header}.{claims}"),
        &format!("{header}.{claims}.{signature}.{signature}"),
    ] {
        assert!(keys(&[jwk()]).check(signed.as_bytes()).is_err(), "{signed}");
    }
}

#[test]
fn a_grant_with_no_key_id_is_malformed() {
    let header = with(header(), "kid", Value::Null);
    assert_fault(&sign(&broker(), &header, &claims()), Fault::Malformed);
}

#[test]
fn a_signed_grant_that_leaves_something_out_is_malformed() {
    for claim in ["aud", "mapping", "sub", "cnf", "protocol", "exp"] {
        let claims = with(claims(), claim, Value::Null);
        assert_fault(&sign(&broker(), &header(), &claims), Fault::Malformed);
    }
    let short = json!({ "kty": "OKP", "crv": "X25519", "x": "3p7bfXt9wbTT" });
    let curve = json!({
        "kty": "OKP",
        "crv": "Ed25519",
        "x": "3p7bfXt9wbTTW2HC7OQ1Nz-DQ8hbeGdNrfx-FG-IK08",
    });
    for jwk in [short, curve] {
        let claims = with(claims(), "cnf", json!({ "jwk": jwk }));
        assert_fault(&sign(&broker(), &header(), &claims), Fault::Malformed);
    }
}

#[test]
fn a_claim_that_is_not_known_is_passed_over_and_a_protocol_that_is_not_known_is_kept() {
    let claims = with(claims(), "iat", json!(1));
    let claims = with(claims, "protocol", json!("TLS_1_3"));
    let signed = sign(&broker(), &header(), &claims);

    let expected = Grant {
        protocol: Protocol::Unknown("TLS_1_3".into()),
        ..grant()
    };
    assert_eq!(
        keys(&[jwk()]).check(signed.as_bytes()),
        Ok(expected.clone())
    );
    assert_eq!(Grant::read_unchecked(&signed), Some(expected));
}

#[test]
fn what_is_not_a_key_set_is_none() {
    for json in ["", "{}", "[]", "{\"keys\":{}}", "no"] {
        assert!(Keys::read(json.as_bytes()).is_none(), "{json}");
    }
}
