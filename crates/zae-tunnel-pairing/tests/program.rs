//! What the program does with an input that is not a session's start. With one, it is
//! proven against the real service by the pairings' run (`scripts/pairings/run.mjs`).

use std::{
    io::Write,
    process::{Command, Stdio},
};

fn run(input: &str) -> (Option<i32>, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_zae-tunnel-pairing"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap();
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

#[test]
fn an_input_that_is_not_a_sessions_start_is_refused_and_not_shown() {
    for input in ["", "a-token", r#"{"SessionId":"s","TokenValue":"secret"}"#] {
        let (code, stdout, stderr) = run(input);

        assert_eq!(code, Some(1), "{input}");
        assert_eq!(stdout, "", "{input}");
        assert_eq!(
            stderr,
            "zae-tunnel-pairing: its input is not what AWS answers a session's start\n"
        );
    }
}

#[test]
fn a_stream_address_with_no_tls_is_refused_before_anything_is_listened_on() {
    let start = r#"{"SessionId":"s","TokenValue":"t","StreamUrl":"ws://example.invalid/x"}"#;

    let (code, stdout, stderr) = run(start);

    assert_eq!(code, Some(1));
    assert_eq!(stdout, "");
    assert_eq!(
        stderr,
        "zae-tunnel-pairing: its input holds no address of a session's stream\n"
    );
}
