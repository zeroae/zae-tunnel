//! `zae-tunnel-rust-example <BROKER> <TUNNEL> <SERVICE>`, where the service is an app
//! that sends back what it gets, as the test app's `echo` does. It prints what it saw.
//!
//! `zae-tunnel-rust-example listen <BROKER> <TUNNEL> <SERVICE>...` prints where it listens
//! for each service, and how many sessions and further grants it had the broker asked for.
//! It prints how many again at each line of its standard input. Once that ends, it opens a
//! stream to each service, and prints how many at last.
//!
//! `zae-tunnel-rust-example hold <BROKER> <TUNNEL> <SERVICE> <SECONDS>` holds one stream to
//! such an app for so long, and prints how many sessions and further grants that took.
//!
//! `zae-tunnel-rust-example transfer <BROKER> <TUNNEL> <SINK> <SOURCE> <BYTES> [<RATE_CAP>]`
//! sends so many bytes to a service at the test app's `sink`, then has as many sent from one
//! to its `source`, and prints how long each way took. `RATE_CAP` is the most bytes a second
//! that it sends. What the device sends is under the cap of its own configuration.
//!
//! `zae-tunnel-rust-example cut <BROKER> <TUNNEL> <SERVICE> [SECONDS]` sends 64 MiB
//! through a listener for a service at an app that sends back what it gets, and has its
//! own network carry nothing for so many seconds, 60 by default, once a quarter is back.
//! It prints how many sessions were started and resumed, and whether all came back over a
//! connection that stayed open.
//!
//! `zae-tunnel-rust-example subset <BROKER> <TUNNEL> <ECHO> <SINK> <SOURCE> <BYTES>` is the
//! short subset that every merge to `main` runs: over one session, it echoes a payload
//! through a service at the test app's `echo`, then sends so many bytes to one to its
//! `sink` while as many come from one to its `source`, and times small echoes meanwhile.
//! It prints what it saw, and exits with 1 when a checksum does not match, when it
//! started other than one session, or when that session has no hybrid key exchange, which
//! a client and an agent of this release have with nothing set. The rate and the echo's
//! delay are recorded only.
//!
//! The checks of the full list, each of which prints what it saw and exits with 1 when
//! what it checks did not hold:
//!
//! - `streams <BROKER> <TUNNEL> <FIRST> <SECOND> <COUNT>` opens so many streams at once,
//!   to two services to apps that send back what they get, over one session.
//! - `quiet <BROKER> <TUNNEL> <SERVICE> <SECONDS>` has a stream say nothing for so long,
//!   and then echo.
//! - `asleep <BROKER> <TUNNEL> <SERVICE> <SECONDS>` starts this program as a client that
//!   holds a stream (`held`), stops that process for so long, and lets it go on.
//! - `held <BROKER> <TUNNEL> <SERVICE>` holds a stream, prints `ready`, and has it echo
//!   once more after a line of its standard input, or its end.
//! - `lost <BROKER> <TUNNEL> <SERVICE>` holds a stream, prints `ready`, and waits for
//!   its session to be ended from outside; then it connects again.
//! - `expired <BROKER> <TUNNEL> <SERVICE>` holds a stream, and withholds every further
//!   grant, until the stream ends.
//! - `unknown <BROKER> <TUNNEL> <SERVICE>` holds a stream, prints `ready`, and opens
//!   another each second, in the same session, until the device refuses one.
//! - `stranger <ANSWER> <TUNNEL_ID> <TUNNEL_KEY>` speaks to the device over a session that
//!   AWS started outside the broker. `ANSWER` is a file with AWS's answer to
//!   `StartSession`, and `TUNNEL_KEY` the `x` of the tunnel's key as a JWK.
//!
//! It uses the sign-in that `zae-tunnel auth login <BROKER>` keeps. What fails is printed by
//! the name of its error, and the program exits with 1.

use std::{env, num::NonZeroU64, path::PathBuf, pin::Pin, process::ExitCode, time::Duration};

use tokio::io::{AsyncBufReadExt, BufReader, stdin};
use zae_tunnel_client::{AccessToken, COMMAND_LINE_CLIENT_DOCUMENT, Error, SignIn};
use zae_tunnel_rust_example::{
    Listening, Started, expired, held, hold, lost, show, streams, transfer, unknown,
};

const USAGE: &str = "\
usage: zae-tunnel-rust-example <BROKER> <TUNNEL> <SERVICE>
       zae-tunnel-rust-example listen <BROKER> <TUNNEL> <SERVICE>...
       zae-tunnel-rust-example hold <BROKER> <TUNNEL> <SERVICE> <SECONDS>
       zae-tunnel-rust-example transfer <BROKER> <TUNNEL> <SINK> <SOURCE> <BYTES> [<RATE_CAP>]
       zae-tunnel-rust-example cut <BROKER> <TUNNEL> <SERVICE> [SECONDS]
       zae-tunnel-rust-example subset <BROKER> <TUNNEL> <ECHO> <SINK> <SOURCE> <BYTES>
       zae-tunnel-rust-example streams <BROKER> <TUNNEL> <FIRST> <SECOND> <COUNT>
       zae-tunnel-rust-example quiet <BROKER> <TUNNEL> <SERVICE> <SECONDS>
       zae-tunnel-rust-example asleep <BROKER> <TUNNEL> <SERVICE> <SECONDS>
       zae-tunnel-rust-example held <BROKER> <TUNNEL> <SERVICE>
       zae-tunnel-rust-example lost <BROKER> <TUNNEL> <SERVICE>
       zae-tunnel-rust-example expired <BROKER> <TUNNEL> <SERVICE>
       zae-tunnel-rust-example unknown <BROKER> <TUNNEL> <SERVICE>
       zae-tunnel-rust-example stranger <ANSWER> <TUNNEL_ID> <TUNNEL_KEY>";

/// The commands, none of which is a broker's URL.
const COMMANDS: [&str; 13] = [
    "listen", "hold", "transfer", "cut", "subset", "streams", "quiet", "asleep", "held", "lost",
    "expired", "unknown", "stranger",
];

/// How many bytes each of the many streams has echoed.
const STREAM_BYTES: usize = 64 * 1024;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let arguments: Vec<_> = env::args().skip(1).collect();
    let done = match &arguments[..] {
        [listens, broker, tunnel, services @ ..] if listens == "listen" && !services.is_empty() => {
            listen(broker, tunnel, services).await
        }
        [subsets, broker, tunnel, echo, sink, source, bytes] if subsets == "subset" => {
            let Ok(bytes) = bytes.parse() else {
                return usage();
            };
            run_subset(broker, tunnel, [echo, sink, source], bytes).await
        }
        [broker, tunnel, service] if !COMMANDS.contains(&broker.as_str()) => {
            connect(broker, tunnel, service).await
        }
        [command, broker, tunnel, first, second, count] if command == "streams" => {
            let Ok(count) = count.parse() else {
                return usage();
            };
            many_streams(broker, tunnel, [first, second], count).await
        }
        [command, broker, tunnel, service, seconds]
            if command == "quiet" || command == "asleep" =>
        {
            let Ok(seconds) = seconds.parse() else {
                return usage();
            };
            let time = Duration::from_secs(seconds);
            match command.as_str() {
                "quiet" => quiet(broker, tunnel, service, time).await,
                _ => asleep(broker, tunnel, service, time).await,
            }
        }
        [command, broker, tunnel, service]
            if ["held", "lost", "expired", "unknown"].contains(&command.as_str()) =>
        {
            held_until_ended(command, broker, tunnel, service).await
        }
        [command, answer, tunnel, key] if command == "stranger" => {
            stranger(answer, tunnel, key).await
        }
        [cuts, broker, tunnel, service, seconds @ ..] if cuts == "cut" && seconds.len() <= 1 => {
            let seconds = seconds.first().map_or(Ok(60), |seconds| seconds.parse());
            let Ok(seconds) = seconds else {
                return usage();
            };
            cut(broker, tunnel, service, Duration::from_secs(seconds)).await
        }
        [holds, broker, tunnel, service, seconds] if holds == "hold" => {
            let Ok(seconds) = seconds.parse() else {
                return usage();
            };
            hold_for(broker, tunnel, service, Duration::from_secs(seconds)).await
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

/// What a check found, printed, and an error when it did not hold.
fn checked(found: impl std::fmt::Display, passed: bool, what: &str) -> Result<(), Error> {
    println!("{found}");
    match passed {
        true => Ok(()),
        false => Err(Error::SessionLost(format!("{what} did not hold"))),
    }
}

/// Prints `ready`, at once.
fn ready() {
    println!("ready");
    let _ = std::io::Write::flush(&mut std::io::stdout());
}

async fn many_streams(
    broker: &str,
    tunnel: &str,
    services: [&str; 2],
    count: usize,
) -> Result<(), Error> {
    let token = token(broker)?;
    let found = streams(broker, token, tunnel, services, count, STREAM_BYTES).await?;
    let passed = found.passed();
    checked(found, passed, "the many streams")
}

async fn quiet(broker: &str, tunnel: &str, service: &str, time: Duration) -> Result<(), Error> {
    let token = token(broker)?;
    let found = zae_tunnel_rust_example::quiet(broker, token, tunnel, service, time).await?;
    let passed = found.passed();
    checked(found, passed, "the quiet stream")
}

async fn asleep(broker: &str, tunnel: &str, service: &str, time: Duration) -> Result<(), Error> {
    let program = env::current_exe().map_err(|error| Error::SessionLost(error.to_string()))?;
    let arguments = ["held", broker, tunnel, service];
    let found = zae_tunnel_rust_example::asleep(&program, &arguments, time).await?;
    let passed = found.passed;
    checked(found, passed, "the sleeping client")
}

/// `held`, `lost`, `expired` and `unknown`.
async fn held_until_ended(
    command: &str,
    broker: &str,
    tunnel: &str,
    service: &str,
) -> Result<(), Error> {
    let token = token(broker)?;
    match command {
        "held" => {
            // A line, or the end: what the line says does not matter.
            let wake = async {
                let _ = BufReader::new(stdin()).lines().next_line().await;
            };
            let found = held(broker, token, tunnel, service, ready, wake).await?;
            let passed = found.passed();
            checked(found, passed, "the held stream")
        }
        "lost" => {
            let found = lost(broker, token, tunnel, service, ready).await?;
            let passed = found.lost();
            checked(found, passed, "the lost session")
        }
        "expired" => {
            let found = expired(broker, token, tunnel, service).await?;
            let passed = found.expired();
            checked(found, passed, "the expired grant")
        }
        _ => {
            let found = unknown(broker, token, tunnel, service, ready).await?;
            let passed = found.passed();
            checked(found, passed, "the unknown service")
        }
    }
}

async fn stranger(answer: &str, tunnel: &str, key: &str) -> Result<(), Error> {
    let unreadable = |why: String| Error::BrokerUnreachable(format!("{answer}: {why}"));
    let text = std::fs::read_to_string(answer).map_err(|error| unreadable(error.to_string()))?;
    let started = Started::parse(&text).ok_or_else(|| unreadable("not AWS's answer".into()))?;
    let met = zae_tunnel_rust_example::stranger(&started, tunnel, key).await?;
    let passed = met.passed();
    checked(met, passed, "the stranger's silent close")
}

/// A current access token, as the client asks for one.
type Token = Pin<Box<dyn Future<Output = Result<AccessToken, Error>> + Send>>;

/// What gives the client a current access token, from the sign-in that the command-line
/// client keeps.
fn token(broker: &str) -> Result<impl Fn() -> Token + Send + Sync + 'static, Error> {
    let sign_in = sign_in(broker)?;
    Ok(move || {
        let sign_in = sign_in.clone();
        Box::pin(async move { sign_in.access_token().await }) as Token
    })
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::FAILURE
}

async fn connect(broker: &str, tunnel: &str, service: &str) -> Result<(), Error> {
    let sign_in = sign_in(broker)?;
    let token = move || {
        let sign_in = sign_in.clone();
        async move { sign_in.access_token().await }
    };
    let shown = show(broker, token, tunnel, service).await?;
    println!("{shown}");
    Ok(())
}

async fn cut(broker: &str, tunnel: &str, service: &str, seconds: Duration) -> Result<(), Error> {
    let sign_in = sign_in(broker)?;
    let token = move || {
        let sign_in = sign_in.clone();
        async move { sign_in.access_token().await }
    };
    let cut = zae_tunnel_rust_example::cut(broker, token, tunnel, service, seconds, 64 << 20);
    let cut = cut.await?;
    println!("{cut}");
    match cut.sessions == 1 && cut.intact && cut.stayed_open {
        true => Ok(()),
        false => Err(Error::SessionLost("the transfer did not go on".into())),
    }
}

async fn hold_for(broker: &str, tunnel: &str, service: &str, time: Duration) -> Result<(), Error> {
    let sign_in = sign_in(broker)?;
    let token = move || {
        let sign_in = sign_in.clone();
        async move { sign_in.access_token().await }
    };
    println!("{}", hold(broker, token, tunnel, service, time).await?);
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
    services: [&str; 3],
    bytes: u64,
) -> Result<(), Error> {
    let sign_in = sign_in(broker)?;
    let token = move || {
        let sign_in = sign_in.clone();
        async move { sign_in.access_token().await }
    };
    let subset = zae_tunnel_rust_example::subset(broker, token, tunnel, services, bytes).await?;
    println!("{subset}");
    match subset.passed() {
        true => Ok(()),
        false => Err(Error::SessionLost("the short subset did not pass".into())),
    }
}

async fn listen(broker: &str, tunnel: &str, services: &[String]) -> Result<(), Error> {
    let sign_in = sign_in(broker)?;
    let token = move || {
        let sign_in = sign_in.clone();
        async move { sign_in.access_token().await }
    };
    let report = |error| eprintln!("{error}");
    let listening = Listening::start(broker, token, tunnel, services, report).await?;
    for (service, listener) in listening.listeners() {
        println!("{service} {}", listener.local_addr());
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

/// The sign-in that the command-line client keeps, renewed as the command line's own
/// client document, as the command line renews it.
fn sign_in(broker: &str) -> Result<SignIn, Error> {
    let folder = match env::var_os("ZAE_TUNNEL_CONFIG_DIR").filter(|folder| !folder.is_empty()) {
        Some(folder) => PathBuf::from(folder),
        None => dirs::config_local_dir()
            .unwrap_or_default()
            .join("zae-tunnel"),
    };
    SignIn::with_client_document(broker, folder.join("sign-in"), COMMAND_LINE_CLIENT_DOCUMENT)
}
