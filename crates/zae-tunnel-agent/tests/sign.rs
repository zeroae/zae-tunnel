//! Signature Version 4, against AWS's published test suite: `tests/aws-signing-test-suite`
//! of `awslabs/aws-c-auth` at commit fb4ec3c199bacbb7872853eb4c574dd2de9267a2.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::{Engine, prelude::BASE64_STANDARD};
use http::Request;
use rsa::{
    PublicKey,
    pkcs8::DecodePublicKey,
    pss::{Signature, VerifyingKey},
    signature::Verifier,
};
use sha2::{Digest, Sha256};
use zae_tunnel_agent::{
    NodeKey, NotAKey,
    sign::{Identity, Scope, sign},
};

const SCOPE: Scope<'static> = Scope {
    region: "us-east-1",
    service: "service",
};

/// 2015-08-30T12:36:00Z.
fn now() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_440_938_160)
}

fn authorization(method: &str, target: &str, session_token: Option<&str>) -> String {
    let uri = format!("https://example.amazonaws.com{target}");
    let request = Request::builder().method(method).uri(uri);
    let mut request = request.body(Vec::new()).unwrap();
    let identity = Identity::Role {
        access_key_id: "AKIDEXAMPLE",
        secret_access_key: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY",
        session_token,
    };
    sign(&mut request, &SCOPE, now(), &identity);
    assert_eq!(request.headers()["x-amz-date"], "20150830T123600Z");
    let authorization = &request.headers()["authorization"];
    assert!(authorization.is_sensitive());
    authorization.to_str().unwrap().to_owned()
}

#[test]
fn a_roles_signature_is_the_one_aws_published() {
    // The name of each case is the suite's.
    for (name, method, target, signature) in [
        (
            "get-vanilla",
            "GET",
            "/",
            "5fa00fa31553b73ebf1942676e86291e8372ff2a2260956d9b8aae1d763fbf31",
        ),
        (
            "get-utf8",
            "GET",
            "/ሴ",
            "8318018e0b0f223aa2bbf98705b62bb787dc9c0e678f255a891fd03141be5d85",
        ),
        (
            "get-unreserved",
            "GET",
            "/-._~0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz",
            "07ef7494c76fa4850883e2b006601f940f8a34d404d0cfa977f52a65bbf5f24f",
        ),
        (
            "get-vanilla-query-order-key-case",
            "GET",
            "/?Param2=value2&Param1=value1",
            "b97d918cfa904a5beff61c982a1b6f458b799221646efd99d3219ec94cdf2500",
        ),
        (
            "post-vanilla-query",
            "POST",
            "/?Param1=value1",
            "28038455d6de14eafc1f9222cf5aa6f1a96197d7deb8263271d420d138af7f11",
        ),
    ] {
        assert_eq!(
            authorization(method, target, None),
            format!(
                "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/service/aws4_request, \
                 SignedHeaders=host;x-amz-date, Signature={signature}"
            ),
            "{name}"
        );
    }
}

#[test]
fn a_session_token_is_signed_too() {
    // The case post-sts-header-before.
    let token = "AQoDYXdzEPT//////////wEXAMPLEtc764bNrC9SAPBSM22wDOk4x4HIZ8j4FZTwdQWLWsKWHGBuFqwAeMicRXmxfpSPfIeoIYRqTflfKD8YUuwthAx7mSEI/qkPpKPi/kMcGdQrmGdeehM4IC1NtBmUpp2wUE8phUZampKsburEDy0KPkyQDYwT7WZ0wq5VSXDvp75YU9HFvlRd8Tx6q6fE8YQcHNVXAkiY9q6d+xo0rKwT38xVqr7ZD0u0iPPkUL64lIZbqBAz+scqKmlzm8FDrypNC9Yjc8fPOLn9FX9KSYvKTr4rvx3iSIlTJabIQwj2ICCR/oLxBA==";
    assert_eq!(
        authorization("POST", "/", Some(token)),
        "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/service/aws4_request, \
         SignedHeaders=host;x-amz-date;x-amz-security-token, \
         Signature=85d96828115b5dc0cfc3bd16ad9e210dd772bbebba041836c64533a82be05ead"
    );
}

/// A key of `openssl genrsa -traditional 2048`, in PKCS #1's DER and base64, and its
/// public half as `openssl rsa -pubout` has it. It was made for these tests, and proves
/// nothing anywhere.
const KEY: &str = include_str!("key/private.txt");
const PUBLIC_KEY: &str = include_str!("key/public.txt");

#[test]
fn a_nodes_key_is_kept_and_sent_as_openssl_has_it() {
    let key = NodeKey::parse(KEY.trim()).unwrap();

    assert_eq!(key.private(), KEY.trim());
    assert_eq!(key.public(), PUBLIC_KEY.trim());
    assert_eq!(format!("{key:?}"), "NodeKey(..)");
    for wrong in ["", "not base64!", "bm90IGEga2V5"] {
        assert_eq!(NodeKey::parse(wrong).err(), Some(NotAKey), "{wrong}");
    }
}

#[test]
fn a_node_signs_as_awss_agent_does() {
    let key = NodeKey::parse(KEY.trim()).unwrap();
    let request = Request::builder()
        .method("POST")
        .uri("https://ssm.us-east-1.amazonaws.com/")
        .header("content-type", "application/x-amz-json-1.1");
    let mut request = request.body(b"{}".to_vec()).unwrap();
    let identity = Identity::Node {
        instance_id: "mi-0123",
        key: &key,
    };
    let scope = Scope {
        region: "us-east-1",
        service: "ssm",
    };
    sign(&mut request, &scope, now(), &identity);

    let authorization = request.headers()["authorization"].to_str().unwrap();
    let before = "AWS4-HMAC-SHA256 Credential=mi-0123/20150830/us-east-1/ssm/aws4_request, \
                  SignedHeaders=content-type;host;x-amz-date, Signature=";
    let after = ", SignedHeaderValues=content-type=application/x-amz-json-1.1;\
                 x-amz-date=20150830T123600Z";
    let signature = authorization.strip_prefix(before).unwrap();
    let signature = signature.strip_suffix(after).unwrap();

    // The digest of the body `{}`, and of the request as Signature Version 4 says it.
    let canonical = "POST\n/\n\ncontent-type:application/x-amz-json-1.1\n\
        host:ssm.us-east-1.amazonaws.com\nx-amz-date:20150830T123600Z\n\n\
        content-type;host;x-amz-date\n\
        44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a";
    let digest: String = Sha256::digest(canonical)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let to_sign = format!(
        "AWS4-HMAC-SHA256\n20150830T123600Z\n20150830/us-east-1/ssm/aws4_request\n{digest}"
    );
    let public = BASE64_STANDARD.decode(key.public()).unwrap();
    let public = PublicKey::from_public_key_der(&public).unwrap();
    let verifier = VerifyingKey::<Sha256>::new_with_salt_len(public, 32);
    let signature = BASE64_STANDARD.decode(signature).unwrap();
    let signature = Signature::try_from(&*signature).unwrap();
    verifier.verify(to_sign.as_bytes(), &signature).unwrap();
}

#[test]
fn a_new_key_is_another_each_time() {
    let key = NodeKey::generate();

    assert_ne!(key.public(), NodeKey::generate().public());
    assert_eq!(
        NodeKey::parse(&key.private()).unwrap().public(),
        key.public()
    );
}
