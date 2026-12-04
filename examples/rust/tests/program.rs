//! What the program does with arguments it cannot use: it prints its usage and exits 1.

use std::process::Command;

#[test]
fn a_command_with_too_few_arguments_prints_the_usage() {
    for arguments in [
        &["subset", "https://broker.example", "home"][..],
        &["transfer", "https://broker.example", "home"],
        &["hold", "https://broker.example", "home"],
        &[
            "streams",
            "https://broker.example",
            "home",
            "echo",
            "echo-2",
        ],
        &["quiet", "https://broker.example", "home", "echo"],
        &["asleep", "https://broker.example", "home", "echo"],
        &["held", "https://broker.example", "home"],
        &["lost", "https://broker.example", "home"],
        &["expired", "https://broker.example", "home"],
        &["unknown", "https://broker.example", "home"],
        &["stranger", "answer.json", "tunnel-1"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_zae-tunnel-rust-example"))
            .args(arguments)
            .env("ZAE_TUNNEL_CONFIG_DIR", env!("CARGO_TARGET_TMPDIR"))
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);

        assert_eq!(output.status.code(), Some(1), "{arguments:?}");
        assert!(stderr.starts_with("usage: "), "{arguments:?}: {stderr}");
    }
}
