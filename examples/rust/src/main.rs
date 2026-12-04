//! `zae-tunnel-rust-example <BROKER> <TUNNEL> <MAPPING>`, where the mapping is to an app
//! that sends back what it gets, as the test app's `echo` does. It prints what it saw.
//!
//! `zae-tunnel-rust-example listen <BROKER> <TUNNEL> <MAPPING>...` prints where it listens
//! for each mapping, and how many sessions and further grants it had the broker asked for.
//! It prints how many again at each line of its standard input. Once that ends, it opens a
//! stream to each mapping, and prints how many at last.
//!
//! `zae-tunnel-rust-example hold <BROKER> <TUNNEL> <MAPPING> <SECONDS>` holds one stream to
//! such an app for so long, and prints how many sessions and further grants that took.
//!
//! `zae-tunnel-rust-example transfer <BROKER> <TUNNEL> <SINK> <SOURCE> <BYTES> [<RATE_CAP>]`
//! sends so many bytes to a mapping to the test app's `sink`, then has as many sent from one
//! to its `source`, and prints how long each way took. `RATE_CAP` is the most bytes a second
//! that it sends. What the box sends is under the cap of the box's configuration.
//!
//! `zae-tunnel-rust-example cut <BROKER> <TUNNEL> <MAPPING> [SECONDS]` sends 64 MiB
//! through a listener for a mapping to an app that sends back what it gets, and has its
//! own network carry nothing for so many seconds, 60 by default, once a quarter is back.
//! It prints how many sessions were started and resumed, and whether all came back over a
//! connection that stayed open.
//!
//! `zae-tunnel-rust-example subset <BROKER> <TUNNEL> <ECHO> <SINK> <SOURCE> <BYTES>` is the
//! short subset that every merge to `main` runs: over one session, it echoes a payload
//! through a mapping to the test app's `echo`, then sends so many bytes to one to its
//! `sink` while as many come from one to its `source`, and times small echoes meanwhile.
//! It prints what it saw, and exits with 1 when a checksum does not match or when it
//! started other than one session. The rate and the echo's delay are recorded only.
//!
//! It uses the sign-in that `zae-tunnel sign-in <BROKER>` keeps. What fails is printed by
//! the name of its error, and the program exits with 1.

use std::{env, num::NonZeroU64, path::PathBuf, process::ExitCode, time::Duration};

use tokio::io::{AsyncBufReadExt, BufReader, stdin};
use zae_tunnel_client::{Error, SignIn};
use zae_tunnel_rust_example::{Listening, hold, show, transfer};

const USAGE: &str = "\
usage: zae-tunnel-rust-example <BROKER> <TUNNEL> <MAPPING>
       zae-tunnel-rust-example listen <BROKER> <TUNNEL> <MAPPING>...
       zae-tunnel-rust-example hold <BROKER> <TUNNEL> <MAPPING> <SECONDS>
       zae-tunnel-rust-example transfer <BROKER> <TUNNEL> <SINK> <SOURCE> <BYTES> [<RATE_CAP>]
       zae-tunnel-rust-example cut <BROKER> <TUNNEL> <MAPPING> [SECONDS]
       zae-tunnel-rust-example subset <BROKER> <TUNNEL> <ECHO> <SINK> <SOURCE> <BYTES>";

/// The commands, none of which is a broker's URL.
const COMMANDS: [&str; 5] = ["listen", "hold", "transfer", "cut", "subset"];

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let arguments: Vec<_> = env::args().skip(1).collect();
    let done = match &arguments[..] {
        [listens, broker, tunnel, mappings @ ..] if listens == "listen" && !mappings.is_empty() => {
            listen(broker, tunnel, mappings).await
        }
        [subsets, broker, tunnel, echo, sink, source, bytes] if subsets == "subset" => {
            let Ok(bytes) = bytes.parse() else {
                return usage();
            };
            run_subset(broker, tunnel, [echo, sink, source], bytes).await
        }
        [broker, tunnel, mapping] if !COMMANDS.contains(&broker.as_str()) => {
            connect(broker, tunnel, mapping).await
        }
        [cuts, broker, tunnel, mapping, seconds @ ..] if cuts == "cut" && seconds.len() <= 1 => {
            let seconds = seconds.first().map_or(Ok(60), |seconds| seconds.parse());
            let Ok(seconds) = seconds else {
                return usage();
            };
            cut(broker, tunnel, mapping, Duration::from_secs(seconds)).await
        }
        [holds, broker, tunnel, mapping, seconds] if holds == "hold" => {
            let Ok(seconds) = seconds.parse() else {
                return usage();
            };
            hold_for(broker, tunnel, mapping, Duration::from_secs(seconds)).await
        }
        [
            transfers,
            broker,
            tunnel,
            sink,
            source,
            bytes,
            rate_cap @ ..,
        ] if transfers == "transfer" && rate_cap.len() <= 1 => {
            let rate_cap = rate_cap.first().map(|cap| cap.parse::<NonZeroU64>());
            let (Ok(bytes), Ok(rate_cap)) = (bytes.parse(), rate_cap.transpose()) else {
                return usage();
            };
            transfer_to(broker, tunnel, [sink, source], bytes, rate_cap).await
        }
        _ => return usage(),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::FAILURE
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

async fn hold_for(broker: &str, tunnel: &str, mapping: &str, time: Duration) -> Result<(), Error> {
    let sign_in = sign_in(broker)?;
    let token = move || {
        let sign_in = sign_in.clone();
        async move { sign_in.access_token().await }
    };
    println!("{}", hold(broker, token, tunnel, mapping, time).await?);
    Ok(())
}

async fn transfer_to(
    broker: &str,
    tunnel: &str,
    [sink, source]: [&str; 2],
    bytes: u64,
    rate_cap: Option<NonZeroU64>,
) -> Result<(), Error> {
    let sign_in = sign_in(broker)?;
    let token = move || {
        let sign_in = sign_in.clone();
        async move { sign_in.access_token().await }
    };
    let transferred = transfer(broker, token, tunnel, sink, source, bytes, rate_cap).await?;
    println!("{transferred}");
    Ok(())
}

async fn run_subset(
    broker: &str,
    tunnel: &str,
    mappings: [&str; 3],
    bytes: u64,
) -> Result<(), Error> {
    let sign_in = sign_in(broker)?;
    let token = move || {
        let sign_in = sign_in.clone();
        async move { sign_in.access_token().await }
    };
    let subset = zae_tunnel_rust_example::subset(broker, token, tunnel, mappings, bytes).await?;
    println!("{subset}");
    match subset.passed() {
        true => Ok(()),
        false => Err(Error::SessionLost("the short subset did not pass".into())),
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
