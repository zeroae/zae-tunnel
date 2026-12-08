//! The program opens a browser, which is this program run with the address.

#[path = "../../zae-tunnel-client/tests/stand_in/mod.rs"]
mod stand_in;

use std::process::{Command, ExitCode};

use stand_in::{Deployment, get, sign_in_at};

fn main() -> ExitCode {
    // The browser target in Cargo.toml disables libtest, so nextest needs this
    // executable to list its own test without opening a browser.
    let mut args = std::env::args().skip(1);
    let first = args.next();
    if first.as_deref() == Some("--list") {
        if !args.any(|arg| arg == "--ignored") {
            println!("the_program_opens_the_address_in_a_browser: test");
        }
        return ExitCode::SUCCESS;
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    match first {
        Some(address) if address.starts_with("http://") => {
            runtime.block_on(async { get(&sign_in_at(&address).await).await });
        }
        _ => {
            runtime.block_on(the_program_opens_the_address_in_a_browser());
            println!("test the_program_opens_the_address_in_a_browser ... ok");
        }
    }
    ExitCode::SUCCESS
}

async fn the_program_opens_the_address_in_a_browser() {
    let deployment = Deployment::start().await;
    let home = tempfile::tempdir().unwrap();
    let mut program = Command::new(env!("CARGO_BIN_EXE_zae-tunnel"));
    program
        .args(["auth", "login", &deployment.url])
        .env("ZAE_TUNNEL_CONFIG_DIR", home.path())
        .env("ZAE_TUNNEL_BROWSER", std::env::current_exe().unwrap());

    let output = tokio::task::spawn_blocking(move || program.output().unwrap());
    let output = tokio::time::timeout(std::time::Duration::from_secs(20), output).await;
    let output = output.expect("the program does not end").unwrap();

    assert!(output.status.success(), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(!stderr.contains("could not be opened"), "{stderr}");
    assert_eq!(deployment.state().token_requests.len(), 1);
}
