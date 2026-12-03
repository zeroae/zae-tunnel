//! The one program of zae-tunnel. Its commands for signing in to a deployment are
//! here; each takes one value, the broker's URL, and reads everything else from the
//! broker:
//!
//! - `zae-tunnel sign-in <BROKER>` signs a person in through their browser. It prints
//!   the address it opens, so a browser that does not open can be given it by hand.
//! - `zae-tunnel status <BROKER>` says whether the sign-in still holds. It renews the
//!   access token, and asks nothing.
//! - `zae-tunnel sign-out <BROKER>` removes the sign-in from this machine.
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
    path::PathBuf,
    process::{Command, ExitCode, Stdio},
    thread,
};

use clap::{Args, Parser, Subcommand};
use zae_tunnel_client::{Client, Error, SignIn};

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
}

#[derive(Args)]
struct Deployment {
    /// The broker's URL, such as https://broker.example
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
        Ok(said) => {
            println!("{said}");
            ExitCode::SUCCESS
        }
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
            let sign_in = sign_in(&broker)?;
            let client = Client::new(&broker, move || {
                let sign_in = sign_in.clone();
                async move { sign_in.access_token().await }
            });
            let token = client.map_err(|e| e.to_string())?.access_token().await;
            token.map_err(|error| advice(&error, &broker))?;
            Ok(format!("Signed in to {broker}."))
        }
        Commands::SignOut(Deployment { broker }) => {
            let sign_out = sign_in(&broker)?.sign_out();
            sign_out.map_err(|error| format!("the sign-in cannot be removed: {error}"))?;
            Ok(format!("Signed out of {broker}."))
        }
    }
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
