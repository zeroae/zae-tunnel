//! The program, run as a process of its own with the settings the construct gives the
//! Lambda. Each case stops before the program calls AWS, so none needs AWS or its
//! emulator.

use std::process::{Command, Output, Stdio};

const PROGRAM: &str = env!("CARGO_BIN_EXE_zae-tunnel-issuer");

/// The settings the construct gives the Lambda whatever it is given, with no GitHub App
/// (`packages/zae-tunnel-cdk/src/issuer.ts`).
const SETTINGS: [(&str, &str); 8] = [
    ("ZAE_TUNNEL_ISSUER", "https://issuer.example.test"),
    ("ZAE_TUNNEL_ISSUER_TABLE", "zae-tunnel-test-issuer"),
    ("ZAE_TUNNEL_ISSUER_TOKEN_KEYS", "a-key another-key"),
    ("ZAE_TUNNEL_ISSUER_ADMISSIONS", "[]"),
    (
        "ZAE_TUNNEL_ISSUER_CLIENTS",
        r#"{"documents":[],"registered":[]}"#,
    ),
    ("ZAE_TUNNEL_ISSUER_PAGE_ORIGINS", "[]"),
    ("ZAE_TUNNEL_ISSUER_SIGN_IN_MINUTES", "480"),
    ("ZAE_TUNNEL_ISSUER_ACCESS_TOKEN_MINUTES", "5"),
];

/// A function's program gets its address and its limits from Lambda this way.
fn lambda(program: &mut Command) {
    program
        // None of this process's own, so no credentials that are real.
        .env_clear()
        .env("AWS_REGION", "us-east-1")
        .env("AWS_ACCESS_KEY_ID", "made-up")
        .env("AWS_SECRET_ACCESS_KEY", "made-up")
        .env("AWS_SESSION_TOKEN", "made-up")
        // Nothing listens there.
        .env("AWS_LAMBDA_RUNTIME_API", "127.0.0.1:9")
        .env("AWS_LAMBDA_FUNCTION_NAME", "issuer")
        .env("AWS_LAMBDA_FUNCTION_MEMORY_SIZE", "128")
        .env("AWS_LAMBDA_FUNCTION_VERSION", "$LATEST")
        .env("AWS_LAMBDA_LOG_STREAM_NAME", "stream")
        .env("AWS_LAMBDA_LOG_GROUP_NAME", "group");
    // Windows opens no socket without it.
    if let Some(root) = std::env::var_os("SystemRoot") {
        program.env("SystemRoot", root);
    }
}

fn stopped(change: impl FnOnce(&mut Command)) -> String {
    let mut program = Command::new(PROGRAM);
    lambda(&mut program);
    program.envs(SETTINGS).stderr(Stdio::piped());
    change(&mut program);
    let Output { status, stderr, .. } = program.output().unwrap();
    assert!(!status.success());
    String::from_utf8_lossy(&stderr).into_owned()
}

#[test]
fn the_lambda_stops_at_its_start_when_a_setting_is_missing() {
    for (missing, _) in SETTINGS {
        let stderr = stopped(|program| {
            program.env_remove(missing);
        });
        println!("without {missing}: {stderr}");
        assert!(stderr.contains(missing), "{stderr}");
    }
}

#[test]
fn the_lambda_stops_at_its_start_when_it_has_no_key_to_sign_tokens_with() {
    let stderr = stopped(|program| {
        program.env("ZAE_TUNNEL_ISSUER_TOKEN_KEYS", " ");
    });
    println!("{stderr}");
    assert!(stderr.contains("ZAE_TUNNEL_ISSUER_TOKEN_KEYS"), "{stderr}");
}
