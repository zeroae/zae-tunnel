//! `zae-tunnel-rust-example <BROKER> <TUNNEL> <MAPPING>`, where the mapping is to an app
//! that sends back what it gets, as the test app's `echo` does. It prints what it saw.
//!
//! `zae-tunnel-rust-example listen <BROKER> <TUNNEL> <MAPPING>...` prints where it listens
//! for each mapping, and how many sessions and further grants it had the broker asked for.
//! It prints how many again at each line of its standard input. Once that ends, it opens a
//! stream to each mapping, and prints how many at last.
//!
//! `zae-tunnel-rust-example cut <BROKER> <TUNNEL> <MAPPING> [SECONDS]` sends 64 MiB
//! through a listener for a mapping to an app that sends back what it gets, and has its
//! own network carry nothing for so many seconds, 60 by default, once a quarter is back.
//! It prints how many sessions were started and resumed, and whether all came back over a
//! connection that stayed open.
//!
//! It uses the sign-in that `zae-tunnel sign-in <BROKER>` keeps. What fails is printed by
//! the name of its error, and the program exits with 1.

use std::{env, path::PathBuf, process::ExitCode, time::Duration};

use tokio::io::{AsyncBufReadExt, BufReader, stdin};
use zae_tunnel_client::{Error, SignIn};
use zae_tunnel_rust_example::{Listening, show};

const USAGE: &str = "\
usage: zae-tunnel-rust-example <BROKER> <TUNNEL> <MAPPING>
       zae-tunnel-rust-example listen <BROKER> <TUNNEL> <MAPPING>...
       zae-tunnel-rust-example cut <BROKER> <TUNNEL> <MAPPING> [SECONDS]";

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let arguments: Vec<_> = env::args().skip(1).collect();
    let done = match &arguments[..] {
        [listens, broker, tunnel, mappings @ ..] if listens == "listen" && !mappings.is_empty() => {
            listen(broker, tunnel, mappings).await
        }
        [cuts, broker, tunnel, mapping, seconds @ ..] if cuts == "cut" && seconds.len() < 2 => {
            let seconds = seconds.first().map_or(Ok(60), |seconds| seconds.parse());
            let Ok(seconds) = seconds else {
                eprintln!("{USAGE}");
                return ExitCode::FAILURE;
            };
            cut(broker, tunnel, mapping, Duration::from_secs(seconds)).await
        }
        [broker, tunnel, mapping] if broker != "listen" && broker != "cut" => {
            connect(broker, tunnel, mapping).await
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

async fn connect(broker: &str, tunnel: &str, mapping: &str) -> Result<(), Error> {
    let sign_in = sign_in(broker)?;
    let token = move || {
        let sign_in = sign_in.clone();
        async move { sign_in.access_token().await }
    };
    let shown = show(broker, token, tunnel, mapping).await?;
    println!("{shown}");
    Ok(())
}

async fn cut(broker: &str, tunnel: &str, mapping: &str, seconds: Duration) -> Result<(), Error> {
    let sign_in = sign_in(broker)?;
    let token = move || {
        let sign_in = sign_in.clone();
        async move { sign_in.access_token().await }
    };
    let cut = zae_tunnel_rust_example::cut(broker, token, tunnel, mapping, seconds, 64 << 20);
    let cut = cut.await?;
    println!("{cut}");
    match cut.sessions == 1 && cut.intact && cut.stayed_open {
        true => Ok(()),
        false => Err(Error::SessionLost("the transfer did not go on".into())),
    }
}

async fn listen(broker: &str, tunnel: &str, mappings: &[String]) -> Result<(), Error> {
    let sign_in = sign_in(broker)?;
    let token = move || {
        let sign_in = sign_in.clone();
        async move { sign_in.access_token().await }
    };
    let report = |error| eprintln!("{error}");
    let listening = Listening::start(broker, token, tunnel, mappings, report).await?;
    for (mapping, listener) in listening.listeners() {
        println!("{mapping} {}", listener.local_addr());
    }
    println!("{}", listening.count());
    let mut lines = BufReader::new(stdin()).lines();
    while let Ok(Some(_)) = lines.next_line().await {
        println!("{}", listening.count());
    }
    listening.connect().await?;
    println!("{}", listening.count());
    Ok(())
}

/// The sign-in that the command-line client keeps.
fn sign_in(broker: &str) -> Result<SignIn, Error> {
    let folder = match env::var_os("ZAE_TUNNEL_CONFIG_DIR") {
        Some(folder) => PathBuf::from(folder),
        None => dirs::config_local_dir()
            .unwrap_or_default()
            .join("zae-tunnel"),
    };
    SignIn::new(broker, folder.join("sign-in"))
}
