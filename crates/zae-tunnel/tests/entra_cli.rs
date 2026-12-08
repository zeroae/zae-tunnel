//! Exercises the shipped CLI with process-local TLS fixtures and an empty configuration.
#![cfg(target_os = "linux")]

#[test]
fn bare_host_entra_sign_in_and_scope_isolation() {
    use std::os::unix::fs::PermissionsExt;
    // The fixture also serves as the browser executable. Include it in the test
    // binary so nextest can run the archive in a different checkout.
    let folder = tempfile::tempdir().unwrap();
    let script = folder.path().join("smoke.py");
    std::fs::write(&script, include_bytes!("entra/smoke.py")).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    let result = std::process::Command::new("python3")
        .arg(&script)
        .arg(env!("CARGO_BIN_EXE_zae-tunnel"))
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}
