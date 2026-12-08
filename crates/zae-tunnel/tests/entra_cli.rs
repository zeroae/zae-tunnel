//! Exercises the shipped CLI with process-local TLS fixtures and an empty configuration.
#![cfg(target_os = "linux")]

#[test]
fn bare_host_entra_sign_in_and_scope_isolation() {
    let result = std::process::Command::new("python3")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/entra/smoke.py"))
        .arg(env!("CARGO_BIN_EXE_zae-tunnel"))
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}
