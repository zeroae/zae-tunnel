//! The registration of a tunnel, against recorded exchanges.

mod replay;

use std::fs;

use base64::{Engine, prelude::BASE64_STANDARD};
use replay::{Aws, code};
use serde_json::{Value, json};
use zae_tunnel_agent::{RegisterError, Tunnels, register};

const TUNNEL: &str = "5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11";

#[tokio::test]
async fn a_code_registers_a_tunnel_and_all_it_says_is_kept() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let tunnels = Tunnels::new(home.path().join("tunnels"));

    let registration = register(&code(TUNNEL, "home"), &tunnels, &aws.service()).await;

    let registration = registration.unwrap();
    aws.assert_as_recorded();
    assert_eq!(registration.instance_id, "mi-0123456789abcde01");
    let asked = aws.state().asked[0].body.clone();
    assert_eq!(asked["ActivationCode"], "the activation code");
    assert_eq!(
        asked["ActivationId"],
        "9bb6b5c9-afcd-4bad-8683-51f7e536cc72"
    );

    let file = home
        .path()
        .join("tunnels")
        .join(TUNNEL)
        .join("registration.json");
    let kept: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    assert_eq!(
        kept,
        json!({
            "tunnel": TUNNEL,
            "name": "home",
            "broker": "https://broker.example",
            "region": "us-east-1",
            "instance_id": "mi-0123456789abcde01",
            "fingerprint": asked["Fingerprint"],
            "private_key": registration.private_key,
            "encryption_key": registration.encryption_key,
        })
    );
    let shown = format!("{registration:?}");
    for secret in [&registration.private_key, &registration.encryption_key] {
        assert!(!secret.is_empty() && !shown.contains(secret), "{shown}");
    }
}

#[tokio::test]
async fn each_tunnel_has_an_encryption_key_of_its_own() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let tunnels = Tunnels::new(home.path().join("tunnels"));

    let mut keys = Vec::new();
    for (tunnel, name) in [(TUNNEL, "home"), ("another", "desk")] {
        let registration = register(&code(tunnel, name), &tunnels, &aws.service()).await;
        let key = registration.unwrap().encryption_key;
        let key: [u8; 32] = BASE64_STANDARD.decode(key).unwrap().try_into().unwrap();
        // It has been made with the system's randomness.
        assert_ne!(key, [0; 32]);
        keys.push(key);
    }

    assert_ne!(keys[0], keys[1]);
    // AWS is told of neither.
    for asked in &aws.state().asked {
        let body = asked.body.to_string();
        for key in &keys {
            assert!(!body.contains(&BASE64_STANDARD.encode(key)), "{body}");
        }
    }
}

#[tokio::test]
async fn a_code_works_once() {
    let aws = Aws::replay(&["code-used"]).await;
    let home = tempfile::tempdir().unwrap();
    let tunnels = Tunnels::new(home.path().join("tunnels"));

    let again = register(&code(TUNNEL, "home"), &tunnels, &aws.service()).await;

    aws.assert_as_recorded();
    let error = again.unwrap_err();
    assert!(matches!(error, RegisterError::Used), "{error:?}");
    assert_eq!(
        error.to_string(),
        "the registration code is used: it registers one tunnel, once"
    );
    // Nothing is left that looks like a tunnel.
    let left = fs::read_dir(home.path().join("tunnels")).unwrap();
    assert_eq!(left.count(), 0);
}

#[tokio::test]
async fn a_tunnel_that_is_registered_here_is_not_registered_again() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let tunnels = Tunnels::new(home.path().join("tunnels"));
    let first = register(&code(TUNNEL, "home"), &tunnels, &aws.service()).await;
    let first = first.unwrap();

    let again = register(&code(TUNNEL, "home"), &tunnels, &aws.service()).await;

    assert!(matches!(again, Err(RegisterError::Already)), "{again:?}");
    assert_eq!(aws.state().asked.len(), 1);
    let file = home
        .path()
        .join("tunnels")
        .join(TUNNEL)
        .join("registration.json");
    let kept = fs::read_to_string(file).unwrap();
    assert!(kept.contains(&first.private_key));
}

#[tokio::test]
async fn a_failure_says_which_and_leaves_the_code_to_be_tried_again() {
    let home = tempfile::tempdir().unwrap();
    let tunnels = Tunnels::new(home.path().join("tunnels"));
    let aws = Aws::replay(&["register"]).await;
    for (status, kind, said) in [
        (
            400,
            "InvalidActivation",
            "AWS does not know the registration code: it has expired, or it was removed",
        ),
        (
            400,
            "ActivationExpired",
            "the registration code has expired",
        ),
        (
            400,
            "com.amazonaws.ssm#InvalidActivationException",
            "AWS does not know the registration code: it has expired, or it was removed",
        ),
        (400, "InvalidPublicKey", "AWS refuses: InvalidPublicKey: no"),
        (
            500,
            "InternalServerError",
            "AWS cannot be reached: answered 500 InternalServerError",
        ),
        (
            400,
            "ThrottlingException",
            "AWS cannot be reached: answered 400 ThrottlingException",
        ),
    ] {
        aws.refuse(
            "RegisterManagedInstance",
            status,
            json!({"__type": kind, "message": "no"}),
        );
        let error = register(&code(TUNNEL, "home"), &tunnels, &aws.service()).await;
        assert_eq!(error.unwrap_err().to_string(), said);
    }
    // Each can be tried again, where it is of use.
    aws.recover();
    register(&code(TUNNEL, "home"), &tunnels, &aws.service())
        .await
        .unwrap();
}

#[tokio::test]
async fn a_code_that_no_broker_made_asks_nothing() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let tunnels = Tunnels::new(home.path().join("tunnels"));
    for (tunnel, region) in [
        ("../elsewhere", "us-east-1"),
        ("", "us-east-1"),
        (TUNNEL, "example.com/"),
        (TUNNEL, ""),
    ] {
        let mut code = code(tunnel, "home");
        code.region = region.into();
        let error = register(&code, &tunnels, &aws.service()).await;
        assert!(matches!(error, Err(RegisterError::Malformed)), "{error:?}");
    }
    // What a report would go to.
    for broker in [
        "",
        "broker.example",
        "http://broker.example",
        "http://127.0.0.1:8080",
        "https://broker.example/elsewhere",
        "https://someone@broker.example",
        "ftp://broker.example",
    ] {
        let mut code = code(TUNNEL, "home");
        code.broker = broker.into();
        let error = register(&code, &tunnels, &aws.service()).await;
        let malformed = matches!(error, Err(RegisterError::Malformed));
        assert!(malformed, "{broker}: {error:?}");
    }
    assert_eq!(aws.state().asked.len(), 0);
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[cfg(unix)]
#[tokio::test]
async fn what_is_kept_is_its_users_alone() {
    use std::os::unix::fs::PermissionsExt;

    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let folder = home.path().join("tunnels");
    // It was made by something that does not care.
    fs::create_dir(&folder).unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();

    let tunnels = Tunnels::new(&folder);
    register(&code(TUNNEL, "home"), &tunnels, &aws.service())
        .await
        .unwrap();

    let mode = |path: &std::path::Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let tunnel = folder.join(TUNNEL);
    assert_eq!(mode(&folder), 0o700);
    assert_eq!(mode(&tunnel), 0o700);
    assert_eq!(mode(&tunnel.join("registration.json")), 0o600);
}
