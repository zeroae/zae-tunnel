//! The one program of zae-tunnel. Its commands for signing in to a deployment and for
//! an owner's tunnels are here; each takes the broker's URL, and reads everything else
//! of the deployment from the broker:
//!
//! - `zae-tunnel sign-in <BROKER>` signs a person in through their browser. It prints
//!   the address it opens, so a browser that does not open can be given it by hand.
//! - `zae-tunnel status <BROKER>` says whether the sign-in still holds. It renews the
//!   access token, and asks nothing.
//! - `zae-tunnel sign-out <BROKER>` removes the sign-in from this machine, and revokes
//!   its refresh token. When that fails, as with no network, it says so and the
//!   sign-in is removed all the same.
//! - `zae-tunnel registration-code <BROKER> <NAME>` gets a one-use code that registers
//!   a tunnel of that name on a box. It prints the code alone on its standard output,
//!   and how long it holds on its standard error. The code is a secret while it holds.
//! - `zae-tunnel tunnels <BROKER>` lists the person's tunnels, each with its mappings.
//!   One that no box has registered yet is listed while its code holds.
//!
//! A command that fails prints an error of `zae_tunnel_client::Error` by its name, as
//! in `sign-in needed: not signed in to https://broker.example`, and exits with 1.
//!
//! A sign-in is a refresh token, kept in a file only its user can read, one for each
//! broker, in the `sign-in` folder of the user's own configuration folder:
//! `~/.config/zae-tunnel` (or under `XDG_CONFIG_HOME`) on Linux,
//! `~/Library/Application Support/zae-tunnel` on macOS, `zae-tunnel` in the local
//! profile folder (`%LOCALAPPDATA%`) on Windows. Nothing here reads, asks for or
//! stores AWS credentials.
//!
//! Two environment variables change where things are:
//!
//! - `ZAE_TUNNEL_CONFIG_DIR` is a folder to use in place of the `zae-tunnel` one
//!   above.
//! - `ZAE_TUNNEL_BROWSER` is a program to run in place of the default browser, with
//!   the address as its one argument.

use std::{
    env,
    io::{self, Write},
    path::PathBuf,
    process::{Command, ExitCode, Stdio},
    thread,
};

use clap::{Args, Parser, Subcommand};
use zae_tunnel_client::{Client, Error, Mapping, SignIn, Tunnel};

const CONFIG_DIR: &str = "ZAE_TUNNEL_CONFIG_DIR";
const BROWSER: &str = "ZAE_TUNNEL_BROWSER";

const ENVIRONMENT: &str = "\
Environment:
  ZAE_TUNNEL_CONFIG_DIR  The folder sign-ins are kept in, in place of the user's own
                         configuration folder
  ZAE_TUNNEL_BROWSER     The program run with the address to open, in place of the
                         default browser";

/// Reaches a local port on a box through a tunnel in your own AWS account.
#[derive(Parser)]
#[command(version, after_help = ENVIRONMENT)]
struct Arguments {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Sign in to a deployment through your browser
    SignIn(Deployment),
    /// Say whether you are signed in to a deployment
    Status(Deployment),
    /// Sign out of a deployment on this machine
    SignOut(Deployment),
    /// Get a one-use code that registers a tunnel on a box
    RegistrationCode {
        #[command(flatten)]
        deployment: Deployment,
        /// The tunnel's name: up to 63 lower case letters and digits, with single
        /// hyphens between them
        name: String,
    },
    /// List your tunnels and their mappings
    Tunnels(Deployment),
}

#[derive(Args)]
struct Deployment {
    /// The broker's URL, which starts with https://
    broker: String,
}

fn main() -> ExitCode {
    let Arguments { command } = Arguments::parse();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let result = match runtime {
        Ok(runtime) => runtime.block_on(run(command)),
        Err(error) => Err(error.to_string()),
    };
    match result {
        Ok(said) => match writeln!(io::stdout(), "{said}") {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("the output cannot be written: {error}");
                ExitCode::FAILURE
            }
        },
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// Runs a command, and returns what it says or the error to print.
async fn run(command: Commands) -> Result<String, String> {
    match command {
        Commands::SignIn(Deployment { broker }) => {
            let sign_in = sign_in(&broker)?;
            sign_in.sign_in(open).await.map_err(|e| e.to_string())?;
            Ok(format!("Signed in to {broker}."))
        }
        Commands::Status(Deployment { broker }) => {
            let token = client(&broker)?.access_token().await;
            token.map_err(|error| advice(&error, &broker))?;
            Ok(format!("Signed in to {broker}."))
        }
        Commands::SignOut(Deployment { broker }) => {
            let sign_out = sign_in(&broker)?.sign_out().await;
            sign_out.map_err(|error| error.to_string())?;
            Ok(format!("Signed out of {broker}."))
        }
        Commands::RegistrationCode { deployment, name } => {
            let broker = deployment.broker;
            let code = client(&broker)?.registration_code(&name).await;
            let code = code.map_err(|error| advice(&error, &broker))?;
            eprintln!(
                "Paste this code on the box within {} to register {name}. It works once:",
                minutes(code.expires_in().as_secs()),
            );
            Ok(code.secret().to_owned())
        }
        Commands::Tunnels(Deployment { broker }) => {
            let tunnels = client(&broker)?.tunnels().await;
            let tunnels = tunnels.map_err(|error| advice(&error, &broker))?;
            if tunnels.is_empty() {
                return Ok("You have no tunnels.".into());
            }
            let lines = tunnels.iter().flat_map(lines);
            Ok(lines.collect::<Vec<_>>().join("\n"))
        }
    }
}

/// What is said of a tunnel.
fn lines(tunnel: &Tunnel) -> Vec<String> {
    let mut lines = vec![tunnel.name.to_string()];
    if let Some(seconds) = tunnel.code_expires_in {
        let left = minutes(seconds);
        lines.push(format!(
            "  not registered yet: its code holds for {left} more"
        ));
    }
    for Mapping { name, host, port } in &tunnel.mappings {
        let (name, host) = (plain(name), plain(host));
        // As in an address: the brackets of IPv6 keep the port apart.
        if host.contains(':') {
            lines.push(format!("  {name}  [{host}]:{port}"));
        } else {
            lines.push(format!("  {name}  {host}:{port}"));
        }
    }
    if tunnel.mappings.is_empty() {
        lines.push("  no mappings".into());
    }
    lines
}

/// What a box reported, with nothing in it that controls the terminal or begins
/// another line.
fn plain(reported: &str) -> String {
    let shown = |c: char| -> String {
        match c {
            '\'' | '"' | '\\' => c.into(),
            _ => c.escape_debug().collect(),
        }
    };
    reported.chars().map(shown).collect()
}

/// The time in minutes, the last one begun.
fn minutes(seconds: u64) -> String {
    match seconds.div_ceil(60) {
        1 => "1 minute".into(),
        minutes => format!("{minutes} minutes"),
    }
}

/// The client of whoever is signed in.
fn client(broker: &str) -> Result<Client, String> {
    let sign_in = sign_in(broker)?;
    let client = Client::new(broker, move || {
        let sign_in = sign_in.clone();
        async move { sign_in.access_token().await }
    });
    client.map_err(|error| error.to_string())
}

/// The error, and what to do about it where that is known.
fn advice(error: &Error, broker: &str) -> String {
    match error {
        Error::SignInNeeded(_) => format!("{error}\nTo sign in: zae-tunnel sign-in {broker}"),
        _ => error.to_string(),
    }
}

fn sign_in(broker: &str) -> Result<SignIn, String> {
    let folder = match env::var_os(CONFIG_DIR).filter(|folder| !folder.is_empty()) {
        Some(folder) => PathBuf::from(folder),
        // On Windows the local profile folder, which does not leave the machine.
        None => dirs::config_local_dir()
            .ok_or_else(|| format!("no configuration folder is known: set {CONFIG_DIR}"))?
            .join("zae-tunnel"),
    };
    SignIn::new(broker, folder.join("sign-in")).map_err(|error| error.to_string())
}

/// Opens the address in a browser. It is printed too, for when none opens.
fn open(address: &str) {
    eprintln!("To sign in, open this address in a browser on this machine:\n\n{address}\n");
    let failed = |error| eprintln!("The browser could not be opened: {error}");
    match env::var_os(BROWSER).filter(|browser| !browser.is_empty()) {
        Some(browser) => {
            let started = Command::new(browser)
                .arg(address)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            if let Err(error) = started {
                failed(error);
            }
        }
        None => {
            let address = address.to_owned();
            // Some browsers return only once they are closed.
            thread::spawn(move || webbrowser::open(&address).unwrap_or_else(failed));
        }
    }
}
