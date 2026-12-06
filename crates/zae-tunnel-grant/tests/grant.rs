//! A grant, as it is signed.

use data_encoding::BASE64URL_NOPAD;
use serde_json::{Value, json};
use zae_tunnel_grant::{Grant, Protocol, PublicKey, Refusal};

/// The key of RFC 8037's appendix A.6.
const KEY: &str = "de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f";

fn key() -> PublicKey {
    let bytes = data_encoding::HEXLOWER.decode(KEY.as_bytes()).unwrap();
    PublicKey(bytes.try_into().unwrap())
}

fn grant() -> Grant {
    Grant {
        tunnel: "tunnel-1".into(),
        service: "web".into(),
        owner: "owner-1".into(),
        client_key: key(),
        protocol: Protocol::NoiseIk,
        expires: 1_764_637_200,
    }
}

/// The header and the claims of a grant, or of what is to be signed of it.
fn parts(grant: &str) -> [Value; 2] {
    let mut parts = grant.split('.').map(|part| {
        let json = BASE64URL_NOPAD.decode(part.as_bytes()).unwrap();
        serde_json::from_slice(&json).unwrap()
    });
    [parts.next().unwrap(), parts.next().unwrap()]
}

#[test]
fn what_is_signed_is_the_published_form_of_a_grant() {
    let [header, claims] = parts(&grant().signing_input("key-1"));

    assert_eq!(header, json!({ "alg": "ES256", "kid": "key-1" }));
    let cnf = json!({
        "jwk": {
            "kty": "OKP",
            "crv": "X25519",
            "x": "3p7bfXt9wbTTW2HC7OQ1Nz-DQ8hbeGdNrfx-FG-IK08",
        },
    });
    let expected = json!({
        "aud": "tunnel-1",
        "service": "web",
        "sub": "owner-1",
        "cnf": cnf,
        "protocol": "Noise_IK_25519_ChaChaPoly_SHA256",
        "exp": 1_764_637_200,
    });
    assert_eq!(claims, expected);
}

#[test]
fn a_signed_grant_has_the_signature_after_what_was_signed() {
    let input = grant().signing_input("key-1");

    let signed = zae_tunnel_grant::signed(&input, &[0xfb; 64]);

    let signature = format!("-_v7{}-w", "-_v7".repeat(20));
    assert_eq!(signed, format!("{input}.{signature}"));
}

#[test]
fn each_reason_of_a_refusal_has_its_name() {
    for (refusal, name) in [
        (Refusal::GrantExpired, "grant_expired"),
        (Refusal::ServiceUnknown, "service_unknown"),
        (Refusal::ServiceNotAllowed, "service_not_allowed"),
        (Refusal::ProtocolUnsupported, "protocol_unsupported"),
    ] {
        assert_eq!(serde_json::to_value(refusal).unwrap(), json!(name));
        let read: Refusal = serde_json::from_value(json!(name)).unwrap();
        assert_eq!(read, refusal);
    }
}
