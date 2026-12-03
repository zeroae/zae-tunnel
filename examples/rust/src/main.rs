//! `zae-tunnel-rust-example <BROKER> <TUNNEL> <MAPPING>`, where the mapping is to an app
//! that sends back what it gets, as the test app's `echo` does. It uses the sign-in that
//! `zae-tunnel sign-in <BROKER>` keeps, and prints what it saw. What fails is printed by
//! the name of its error, and the program exits with 1.

use std::{env, path::PathBuf, process::ExitCode};

use zae_tunnel_client::SignIn;
use zae_tunnel_rust_example::show;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let arguments: Vec<_> = env::args().skip(1).collect();
    let [broker, tunnel, mapping] = &arguments[..] else {
        eprintln!("usage: zae-tunnel-rust-example <BROKER> <TUNNEL> <MAPPING>");
        return ExitCode::FAILURE;
    };
    let sign_in = match SignIn::new(broker, folder().join("sign-in")) {
        Ok(sign_in) => sign_in,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let token = move || {
        let sign_in = sign_in.clone();
        async move { sign_in.access_token().await }
    };
    match show(broker, token, tunnel, mapping).await {
        Ok(shown) => {
            println!("{shown}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// The folder that the command-line client keeps its sign-ins in.
fn folder() -> PathBuf {
    match env::var_os("ZAE_TUNNEL_CONFIG_DIR") {
        Some(folder) => folder.into(),
        None => dirs::config_local_dir()
            .unwrap_or_default()
            .join("zae-tunnel"),
    }
}
