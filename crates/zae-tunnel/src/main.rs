//! The one program of zae-tunnel: the agent on a device, and the command-line client.
//!
//! These commands are for a device. They need no sign-in, and no AWS credentials:
//!
//! - `zae-tunnel register` registers a tunnel on this machine. It asks for a registration
//!   code and does not show it, or reads it as a line of its standard input where that
//!   is no terminal. It takes the code as no argument, since a process's arguments are
//!   shown to every other user of this machine.
//! - `zae-tunnel agent run` is the agent. It runs every tunnel that is registered on this
//!   device, and each that is registered meanwhile, in the foreground until it is
//!   stopped. With none registered, it waits for one. It reports each to its broker, and prints a line for what happens to
//!   each. It serves a tunnel's sessions to clients that the broker gave a grant, and
//!   closes any other that this machine turned no plain access on for. Why it did is in the
//!   line that it prints, and not for the caller. Once AWS refuses a tunnel's node, it
//!   asks the broker whether the tunnel's owner removed it; if so, it stops the tunnel,
//!   says so, and removes its keys. A node that AWS no longer knows at all, as after its
//!   owner removed the tunnel while the agent was stopped, cannot ask the broker: the
//!   agent says so and names `zae-tunnel unregister` for it, and keeps trying.
//! - `zae-tunnel unregister <TUNNEL>` removes a tunnel of this machine through its broker,
//!   which ends its sessions and frees its name, and then removes its keys. The agent
//!   that runs it stops serving it within seconds. Where the broker does not answer, the
//!   tunnel is kept, and a second run, or `remove` where its owner is signed in, finishes.
//!   Where AWS no longer knows the tunnel's node, the broker cannot be told, and only its
//!   keys are removed; if the tunnel is still listed, its owner runs `remove`.
//! - `zae-tunnel service add <TUNNEL> <NAME> <TARGET>` adds a service to a tunnel of this
//!   device, `zae-tunnel service change <TUNNEL> <NAME> <TARGET>` gives it another target, and
//!   `zae-tunnel service remove <TUNNEL> <NAME>` removes it. `zae-tunnel service list`
//!   lists this machine's tunnels and their services, or those of the one it is given.
//! - `zae-tunnel service plain-access <TUNNEL> <NAME> <on|off>` turns plain access to a
//!   service on or off. **Plain access skips the encryption and the grant**, as below.
//! - `zae-tunnel agent install` starts the agent now and whenever its person logs in,
//!   and `zae-tunnel agent uninstall` stops it and removes all that `install` set.
//!   Neither needs an administrator, and a second run of either is harmless.
//! - `zae-tunnel agent status` says whether the agent runs, and whether it is installed,
//!   the most it sends, and each tunnel registered here by its full name, with its
//!   services. Of an agent that runs, these are what it serves, as it wrote them at its last
//!   look: where a list cannot be read, it serves the last one that could. Of none, they are
//!   what this machine's files say, which an agent serves when it runs. It asks the agent
//!   nothing: there is no socket between the two.
//! - `zae-tunnel agent set --rate-cap <BYTES|off>` sets what the agent sends, as below.
//!
//! A service's name is up to 63 lower case letters and digits, with single hyphens between
//! them. Its target is a port of this machine, as in `8080`, or a host and a port, as in
//! `localhost:3000`, `192.168.1.10:22` or `[::1]:8080`. A tunnel has at most 64. The agent
//! takes up a change within seconds and reports it to the broker, or does when it starts.
//! Where two tunnels of one name are registered here, each is called by its id, which
//! `service list` shows. A list that cannot be read, as after an edit by hand, is not
//! written over; the agent says so, and serves the last one it could read.
//!
//! A plain session is one with no tunnel layer, as AWS's own client opens it. While plain
//! access to a service is on, AWS can read and alter what such a session carries to it, and
//! whoever the AWS account lets start a session to the device reaches its target. It is off
//! until the command turns it on, and off again for a service that is removed. Nothing else
//! turns it on: the broker has no way to, and is not told of it. A change of the target
//! leaves it as it was. Turned off, it ends the plain sessions that it let in. A session
//! of any other kind than AWS's `Port` is closed whether it is on or off.
//!
//! A plain session names its service with the properties that its document has for it,
//! whose `type` has to be `LocalPortForwarding`:
//!
//! - `portNumber` `1` with no `host` is what the deployment's own document says, which
//!   leaves the caller nothing to choose. It names the service that has plain access,
//!   where one alone has it.
//! - Any other `portNumber`, and the `host` where there is one, names the service with that
//!   target, as in AWS's documents `AWS-StartPortForwardingSession` and
//!   `AWS-StartPortForwardingSessionToRemoteHost`. Without a `host` it is a port of this
//!   device. One that names no service with plain access leads nowhere.
//!
//! The agent sends as fast as it can, unless a person at the device sets a rate cap with
//! `agent set --rate-cap BYTES`: the most bytes a second that it sends in each session,
//! over all of the session's connections together. `agent set --rate-cap off` takes the
//! cap away. The command writes `agent.json` in the folder named below, as in
//! `{"rate_cap": 1000000}`, and refuses to write over one that cannot be read. The agent
//! takes up a change within seconds, in the sessions that are open too, and prints a line
//! for it. While it cannot read the file it says so, and the last cap that it could read
//! holds.
//! What the other end sends is under that end's own cap, as `connect --rate-cap` sets it.
//!
//! `agent install` uses the system's own mechanism for one person, and says what it
//! set and where the agent's log is:
//!
//! - On Linux, a unit of the person's systemd manager, `zae-tunnel-agent.service`, which
//!   starts the agent again after a failure. `install` turns lingering on for the person, so that the agent
//!   runs while they are logged out. Where the system does not allow that, it says that
//!   the agent stops at logout. `uninstall` turns lingering off only where `install`
//!   turned it on. Without a systemd manager there is nothing to install.
//! - On macOS, a LaunchAgent, `com.zeroae.zae-tunnel-agent`, which likewise starts the
//!   agent again. It runs while its
//!   person is logged in at the screen.
//! - On Windows, a value in the person's Run key, `zae-tunnel`. It runs while its person is logged
//!   in, and a console window shows for a moment as it starts. Nothing starts it again
//!   after a failure until the next login.
//!
//! What is installed starts the program from where it was when `install` ran, with the
//! folder that was in use then. A program that is moved or removed does not start from
//! then on, which only Linux's log says: run `agent install` again from
//! the new place. One that is replaced in its place runs on as it was until it is
//! started again: run `agent uninstall` before it is replaced, which Windows needs,
//! and `agent install` after.
//!
//! Releases before `agent run` installed the agent as `zae-tunnel.service` on Linux and
//! `com.zeroae.zae-tunnel` on macOS. `agent install` stops and removes such an agent and
//! installs the one in its place, keeping the lingering that it turned on, and
//! `agent uninstall` removes it as it does the other.
//!
//! These are for signing in to brokers and for an owner's tunnels. A broker is named by
//! its host, as in `tunnel.example.com`, which is the URL `https://tunnel.example.com`, or
//! by its URL: the two name the same broker. Everything else of a deployment is read from
//! its broker. A tunnel is named `[BROKER/]TUNNEL`, as in `tunnel.example.com/desk`, its
//! full name. A bare name is the default broker's, or, on a machine that nobody is signed
//! in on, the one tunnel of that name registered there; the module `name` holds the rule.
//!
//! - `zae-tunnel auth login [BROKER]` signs a person in through their browser. It prints
//!   the address it opens, so a browser that does not open can be given it by hand. The
//!   first broker signed in to on a machine becomes the default broker, and so does one
//!   signed in to while there is no default. With no broker it signs in again to the
//!   default broker.
//! - `zae-tunnel auth whoami` lists every broker that somebody signed in to on this
//!   machine, who is signed in to each, and which is the default. It renews each access
//!   token, to say whether the sign-in still holds, and asks nothing. It fails when one
//!   does not hold, or when nobody is signed in.
//! - `zae-tunnel auth switch <BROKER>` makes a broker that somebody is signed in to the
//!   default.
//! - `zae-tunnel auth logout [BROKER]` removes a sign-in from this machine, and revokes
//!   its refresh token. Then it opens the user pool's sign-out page in the browser, so
//!   that the next sign-in there asks for the password again, and waits up to two
//!   minutes for the browser to come back. When any of that fails, as with no network,
//!   it says so and the sign-in is removed all the same. Sign-ins on other machines
//!   and in other browsers hold. With no broker it signs out of the default broker, and
//!   with `--all` out of every one. Signing out of the default broker leaves no default:
//!   while somebody is signed in to another, `auth login` and `auth logout` with no
//!   broker then fail and name the brokers left, until `auth switch` or the next sign-in
//!   sets one.
//! - `zae-tunnel registration-code <BROKER> <NAME>` gets a one-use code that registers
//!   a tunnel of that name on a device. It prints the code alone on its standard output,
//!   and how long it holds on its standard error. The code is a secret while it holds.
//! - `zae-tunnel list [BROKER]` lists the person's tunnels at every broker they are
//!   signed in to, or at the one named, and the tunnels registered on this machine, each
//!   by its full name with its services. It marks the default broker's, and says whether
//!   each is registered on this machine. One that no device has registered yet is listed
//!   while its code holds. One registered here whose broker nobody is signed in to, or did
//!   not answer, is listed from this machine's record, with its state unknown; a broker
//!   that did not answer fails the command, after the rest is listed.
//! - `zae-tunnel show [BROKER/]TUNNEL` gives one tunnel in full: each service and its
//!   target. On the tunnel's device it gives the device's own list, with each service's
//!   plain access; elsewhere it says that plain access is known at the device alone.
//! - `--json` makes `list`, `show` and `auth whoami` print one JSON document on their
//!   standard output, and nothing else there. No other command takes it.
//! - `zae-tunnel remove <BROKER> <TUNNEL>` removes a tunnel of the person's. Its sessions
//!   end at once, its device can serve it no more and stops, and its name is free. A tunnel
//!   whose code no device has used is removed with its code.
//! - `zae-tunnel connect <BROKER> <TUNNEL> <SERVICE>` opens a port of this machine that
//!   leads to a service, until it is stopped. The first line of its standard output is
//!   where it listens, as in `127.0.0.1:40123`. It prints what ends a connection on its
//!   standard error, by the error's name. Any program on this machine can use the port,
//!   whoever runs it, and reaches the app on the device as whoever is signed in. The port is
//!   at `127.0.0.1` and the system picks it, unless `--port` and `--address` say otherwise.
//!   `--rate-cap` is the most bytes a second that it sends to the device, with no limit by
//!   default.
//!   No session is started before the first connection, which the others share. The
//!   session is kept until the command is stopped, through a network that drops for a
//!   while or a machine that sleeps, and then it is ended. After one that ended or could
//!   not start, the next waits, longer each time up to a minute.
//!
//! A command that fails says why and exits with 1. Those of the second kind print an
//! error of `zae_tunnel_client::Error` by its name, as in `sign-in needed: not signed
//! in to https://broker.example`.
//!
//! What is kept is in files that only their user can read, in the user's own
//! configuration folder: `~/.config/zae-tunnel` (or under `XDG_CONFIG_HOME`) on Linux,
//! `~/Library/Application Support/zae-tunnel` on macOS, `zae-tunnel` in the local
//! profile folder (`%LOCALAPPDATA%`) on Windows. A sign-in is a refresh token, in a
//! file for each broker in the `sign-in` folder there, and `brokers.json` beside it lists
//! the brokers signed in to and the default one. A tunnel that is registered on
//! this machine is a file in a folder of its own in `tunnels`, with the key that proves to
//! AWS that this machine is the tunnel's and with the tunnel's encryption key. Its services
//! are `services.json` there, beside `services.lock`, which a command holds. The agent
//! holds `agent.lock` while it runs, and writes what it serves to `agent-status.json`
//! whenever a look finds that another. Nothing here reads, asks for or stores the AWS
//! credentials of a person.
//!
//! Two environment variables change where things are:
//!
//! - `ZAE_TUNNEL_CONFIG_DIR` is a folder to use in place of the `zae-tunnel` one
//!   above.
//! - `ZAE_TUNNEL_BROWSER` is a program to run in place of the default browser, with
//!   the address as its one argument.
//!
//! Four more are for tests of the agent, with `register` and `agent run`:
//!
//! - `ZAE_TUNNEL_ENDPOINT` is the address on this machine of what stands in for AWS's
//!   services and the broker, as in `http://127.0.0.1:8080`.
//! - `ZAE_TUNNEL_RECORD` is a file to make, in which what crosses to AWS and the
//!   broker is recorded without its secrets, as `zae_tunnel_agent::recording` says.
//! - `ZAE_TUNNEL_UNHEARD` is for how many seconds the client of a session may not be
//!   heard before the agent ends the session, in place of 22 minutes.
//! - `ZAE_TUNNEL_NEW_KEY`, set to `1`, makes each tunnel's node change its key once as
//!   the tunnel starts, as the agent does when AWS asks for another key, which nobody
//!   has seen AWS do yet.

mod agent;
mod auth;
mod list;
mod name;
mod service;

use std::{
    env,
    ffi::OsString,
    io::{self, BufRead, IsTerminal, Read, Write},
    net::IpAddr,
    num::NonZeroU64,
    path::{Path, PathBuf},
    pin::pin,
    process::ExitCode,
    sync::Arc,
    time::{Duration, Instant},
};

use clap::{Args, Parser, Subcommand};
use zae_tunnel_agent::{
    Configuration, Error as NodeError, Event, Lock, RegisterError, Remote, Settings, Tunnels,
    UnregisterError, Unregistered, recording::Recorder,
};
use zae_tunnel_client::{CONFIG_DIR, Client, Error, ListenOptions, configuration_folder};
use zae_tunnel_types::RegistrationCode;

const BROWSER: &str = "ZAE_TUNNEL_BROWSER";
const ENDPOINT: &str = "ZAE_TUNNEL_ENDPOINT";
const RECORD: &str = "ZAE_TUNNEL_RECORD";
const UNHEARD: &str = "ZAE_TUNNEL_UNHEARD";
const NEW_KEY: &str = "ZAE_TUNNEL_NEW_KEY";

/// The machine's configuration, in the configuration folder.
const CONFIGURATION: &str = "agent.json";

/// How long the agent waits for its lock, and between two attempts.
const PATIENCE: Duration = Duration::from_secs(2);
const PAUSE: Duration = Duration::from_millis(100);

/// More than any registration code.
const LONGEST_CODE: u64 = 64 * 1024;

/// The top help, by hand, since `clap` has no headings for commands (ADR 0006). A test
/// keeps it the same as the commands.
const HELP: &str = "\
{about}

{usage-heading} {usage}

\x1b[1;4mTunnels:\x1b[0m
  \x1b[1mlist\x1b[0m               List your tunnels at every broker, and those registered on this machine
  \x1b[1mshow\x1b[0m               Show one tunnel in full: its services and their targets
  \x1b[1mregistration-code\x1b[0m  Get a one-use code that registers a tunnel on a device
  \x1b[1mregister\x1b[0m           Register a tunnel on this machine with a one-use code, which it asks for
  \x1b[1mconnect\x1b[0m            Open a port of this machine that leads to a service, until stopped
  \x1b[1mremove\x1b[0m             Remove a tunnel of yours: its sessions end, and its device serves it no more
  \x1b[1munregister\x1b[0m         Remove a tunnel of this machine through its broker, and then its keys

\x1b[1;4mCommand groups:\x1b[0m
  \x1b[1mservice\x1b[0m            What the tunnels of this machine lead to: add, change, remove, plain-access, list
  \x1b[1mauth\x1b[0m               Sign in to brokers and out of them, and choose the default: login, logout, whoami, switch
  \x1b[1magent\x1b[0m              The agent of this machine, which runs its tunnels: run, install, uninstall, status, set

\x1b[1;4mOptions:\x1b[0m
{options}{after-help}";

/// What the top help says after the options: how a tunnel and a broker are named, and the
/// environment.
const AFTER: &str = "\
A tunnel is named [BROKER/]TUNNEL, as in tunnel.example.com/desk. A broker is named by its
host, as in tunnel.example.com, or by its URL. The first broker you sign in to on a machine
is the default broker, until `auth switch` chooses another, and `auth login` and
`auth logout` with no broker named are for it.

A bare name, as desk, is the default broker's. On a machine that nobody is signed in on, it
is the one tunnel of that name registered there. Where that is not one tunnel, the error
gives the full names to choose from.

Environment:
  ZAE_TUNNEL_CONFIG_DIR  The folder that sign-ins and tunnels are kept in, in place of
                         the user's own configuration folder
  ZAE_TUNNEL_BROWSER     The program run with the address to open, in place of the
                         default browser";

/// Reaches a local port on a device through a tunnel in your own AWS account.
#[derive(Parser)]
#[command(version, help_template = HELP, after_help = AFTER)]
struct Arguments {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Register a tunnel on this machine with a one-use code, which it asks for
    ///
    /// The code is not shown as it is pasted. Where the standard input is no terminal,
    /// its first line is the code.
    Register {
        /// Taken only to say that the code is no argument.
        #[arg(hide = true)]
        not_the_code: Vec<OsString>,
    },
    /// Remove a tunnel of this machine through its broker, which ends its sessions, and
    /// then its keys
    ///
    /// Where AWS no longer knows the tunnel's node, as after its owner removed it, its
    /// broker cannot be told, and only its keys are removed.
    Unregister {
        /// The tunnel's name, or its id
        tunnel: String,
    },
    /// Decide what the tunnels of this machine lead to
    #[command(subcommand)]
    Service(service::Commands),
    /// The agent of this machine, which runs its tunnels
    #[command(subcommand)]
    Agent(agent::Commands),
    /// Sign in to brokers and out of them, and choose the default
    #[command(subcommand)]
    Auth(auth::Commands),
    /// Get a one-use code that registers a tunnel on a device
    RegistrationCode {
        #[command(flatten)]
        deployment: Deployment,
        /// The tunnel's name: up to 63 lower case letters and digits, with single
        /// hyphens between them
        name: String,
    },
    /// Show one tunnel in full: its services and their targets
    Show {
        /// The tunnel, as [BROKER/]TUNNEL
        tunnel: String,
        /// Print it as one JSON document
        #[arg(long)]
        json: bool,
    },
    /// List your tunnels at every broker, and those registered on this machine
    List {
        /// The broker's host or URL, for its tunnels alone
        broker: Option<String>,
        /// Print them as one JSON document
        #[arg(long)]
        json: bool,
    },
    /// Remove a tunnel of yours: its sessions end, and its device serves it no more
    Remove {
        #[command(flatten)]
        deployment: Deployment,
        /// The tunnel's name
        tunnel: String,
    },
    /// Open a port of this machine that leads to a service, until stopped
    ///
    /// Any program on this machine can use the port, whoever runs it, and reaches the app
    /// on the tunnel's device as you.
    Connect {
        #[command(flatten)]
        deployment: Deployment,
        /// The tunnel's name
        tunnel: String,
        /// The service's name
        service: String,
        /// The port to listen on, in place of one that the system picks
        #[arg(long, default_value_t = 0, hide_default_value = true)]
        port: u16,
        /// The address to listen at. At any but a loopback address, whoever reaches this
        /// machine over the network can use the port too
        #[arg(long, default_value = "127.0.0.1")]
        address: IpAddr,
        /// The most bytes a second to send to the tunnel's device, over all connections together
        #[arg(long, value_name = "BYTES")]
        rate_cap: Option<NonZeroU64>,
    },
}

#[derive(Args)]
struct Deployment {
    /// The broker's host, as in tunnel.example.com, or its URL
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
        Commands::Register { not_the_code } => {
            if !not_the_code.is_empty() {
                return Err(
                    "a registration code is no argument: other users of this machine \
                            could see it\nTo register a tunnel: zae-tunnel register"
                        .into(),
                );
            }
            register().await
        }
        Commands::Unregister { tunnel } => unregister(&tunnel).await,
        Commands::Service(command) => {
            let folder = folder()?;
            let runs = || matches!(Lock::take(&lock(&folder)), Ok(None));
            service::run(command, &tunnels(&folder), runs)
        }
        Commands::Agent(command) => agent::run(&command).await,
        Commands::Auth(command) => auth::run(command, &folder()?).await,
        Commands::RegistrationCode { deployment, name } => {
            let broker = deployment.broker;
            let code = client(&broker)?.registration_code(&name).await;
            let code = code.map_err(|error| advice(&error, &broker))?;
            eprintln!(
                "Paste this code on {name}'s device within {} to register it. It works once:",
                minutes(code.expires_in().as_secs()),
            );
            Ok(code.secret().to_owned())
        }
        Commands::Show { tunnel, json } => {
            let folder = folder()?;
            list::show(&tunnel, json, &folder, &tunnels(&folder)).await
        }
        Commands::List { broker, json } => {
            let folder = folder()?;
            list::list(broker, json, &folder, &tunnels(&folder)).await
        }
        Commands::Remove { deployment, tunnel } => {
            let broker = deployment.broker;
            let removed = client(&broker)?.remove(&tunnel).await;
            removed.map_err(|error| advice(&error, &broker))?;
            Ok(format!("Removed {tunnel}. Its sessions have ended."))
        }
        Commands::Connect {
            deployment,
            tunnel,
            service,
            port,
            address,
            rate_cap,
        } => {
            let options = ListenOptions::default().port(port).address(address);
            connect(deployment.broker, &tunnel, &service, options, rate_cap).await
        }
    }
}

/// Listens for a service, until the program is to stop.
async fn connect(
    broker: String,
    tunnel: &str,
    service: &str,
    options: ListenOptions,
    rate_cap: Option<NonZeroU64>,
) -> Result<String, String> {
    let client = client(&broker)?;
    client.set_rate_cap(rate_cap);
    let said = broker.clone();
    let report = move |error| {
        // The connections that come do not depend on somebody who reads this.
        let _ = writeln!(io::stderr(), "{}", advice(&error, &said));
    };
    let options = options.on_error(report);
    let farewell = || Ok("Stopped.".into());
    // From here on, so before anybody is told of the port.
    let mut stop = pin!(stopped());
    let listener = tokio::select! {
        biased;
        () = &mut stop => return farewell(),
        listener = client.listen(tunnel, service, options) => listener,
    };
    let listener = listener.map_err(|error| advice(&error, &broker))?;
    let address = listener.local_addr();
    let who = match address.ip().is_loopback() {
        true => "Any program on this machine",
        false => "Any program on this machine, and whoever reaches it over the network,",
    };
    eprintln!(
        "This port leads to the service {service} of {tunnel}. {who} can use it. To stop: Ctrl+C"
    );
    let written = writeln!(io::stdout(), "{address}");
    written.map_err(|error| format!("the output cannot be written: {error}"))?;
    stop.await;
    // What it connected ends with its session, which is not left live in the account.
    drop(listener);
    client.close().await;
    farewell()
}

async fn register() -> Result<String, String> {
    let folder = folder()?;
    let remote = remote()?;
    let code = read_code().map_err(|error| format!("no code can be read: {error}"))?;
    let code: RegistrationCode = code.parse().map_err(|error| format!("{error}"))?;
    let tunnels = tunnels(&folder);
    let registered = zae_tunnel_agent::register(&code, &tunnels, &remote).await;
    let registration = registered.map_err(|error| {
        let another = format!(
            "where you are signed in: zae-tunnel registration-code {} {}",
            plain(&code.broker),
            code.name
        );
        match error {
            RegisterError::Used | RegisterError::Expired | RegisterError::Unknown => {
                format!("{error}\nTo get another, {another}")
            }
            // AWS may have registered the device all the same.
            RegisterError::Remote(NodeError::Unreachable(_) | NodeError::Unexpected(_)) => {
                format!(
                    "{error}\nThe registration code may be used now. If it is, get \
                     another, {another}"
                )
            }
            _ => error.to_string(),
        }
    })?;
    let next = match Lock::take(&lock(&folder)) {
        Ok(None) => "The agent that runs on this machine brings it online.",
        _ => "To bring it online: zae-tunnel agent run",
    };
    Ok(format!("Registered {}.\n{next}", registration.name))
}

async fn unregister(called: &str) -> Result<String, String> {
    let tunnels = tunnels(&folder()?);
    let removed = zae_tunnel_agent::unregister(called, &tunnels, &remote()?).await;
    let removed = removed.map_err(|error| match &error {
        UnregisterError::Broker(_) => {
            // The name, in case another owner's tunnel on this machine has its id.
            let name = tunnels.find(called).map(|(_, it)| it);
            let (broker, name) = match &name {
                Ok(it) => (plain(&it.broker), it.name.as_str()),
                Err(_) => ("<BROKER>".into(), called),
            };
            format!(
                "{error}\nTry again, or remove it where you are signed in: zae-tunnel \
                 remove {broker} {name}"
            )
        }
        _ => error.to_string(),
    })?;
    Ok(match removed {
        Unregistered::ThroughBroker(registration) => format!(
            "Removed {}. Its broker ended its sessions, and its keys are gone from this machine.",
            registration.name
        ),
        Unregistered::NodeUnknown(registration) => format!(
            "Removed {name} from this machine. AWS no longer knows its node, as after its owner \
             removed it through its broker, so its broker could not be told, and its keys \
             are gone from this machine.\nIf it is still listed, its owner removes it where they \
             are signed in: zae-tunnel remove {broker} {name}",
            name = registration.name,
            broker = plain(&registration.broker),
        ),
    })
}

/// The registration code that a person pastes, or another program writes.
fn read_code() -> io::Result<String> {
    let stdin = io::stdin();
    if stdin.is_terminal() {
        return rpassword::prompt_password("Paste the registration code (it is not shown): ");
    }
    let mut code = String::new();
    stdin.lock().take(LONGEST_CODE).read_line(&mut code)?;
    Ok(code)
}

pub(crate) async fn run_in_foreground() -> Result<String, String> {
    let folder = folder()?;
    let file = lock(&folder);
    let until = Instant::now() + PATIENCE;
    // Whoever looks whether an agent runs has the lock for a moment.
    let lock = loop {
        let lock = Lock::take(&file);
        let lock = lock.map_err(|error| format!("{}: {error}", folder.display()))?;
        match lock {
            Some(lock) => break lock,
            None if Instant::now() < until => tokio::time::sleep(PAUSE).await,
            None => {
                let why = "an agent runs already: it runs every tunnel of yours on this machine";
                return Err(why.into());
            }
        }
    };
    run_tunnels(&folder, lock, stopped()).await
}

/// Runs every tunnel in a folder, until it is to stop.
async fn run_tunnels(
    folder: &Path,
    _lock: Lock,
    stop: impl Future<Output = ()>,
) -> Result<String, String> {
    let remote = remote()?;
    let unheard = unheard()?;
    let report = |tunnel: &str, event: &Event| {
        // The tunnels run on without somebody who reads this.
        let _ = writeln!(io::stdout(), "{}: {event}", plain(tunnel));
    };
    let mut settings = Settings {
        configuration: Configuration::new(folder.join(CONFIGURATION)),
        ..Settings::default()
    };
    settings.tunnel.away = unheard.unwrap_or(settings.tunnel.away);
    settings.new_key = variable(NEW_KEY).is_some_and(|value| value == "1");
    agent::status::forget(folder);
    let serving = settings.serving.subscribe();
    let told = |why: &str| {
        let _ = writeln!(io::stdout(), "this machine: {why}");
    };
    eprintln!("Running the tunnels of this machine. To stop: Ctrl+C");
    let tunnels = tunnels(folder);
    let run = zae_tunnel_agent::run(&tunnels, &remote, &settings, Arc::new(report), stop);
    tokio::select! {
        biased;
        () = run => {}
        () = agent::status::tell(folder, serving, settings.look, told) => {}
    }
    Ok("Stopped.".into())
}

/// Waits until the program is told to stop.
#[cfg(unix)]
async fn stopped() {
    use tokio::signal::unix::{SignalKind, signal};

    let asked = async |kind| match signal(kind) {
        Ok(mut signal) => {
            signal.recv().await;
        }
        // Then it ends the program as it does any other.
        Err(_) => std::future::pending().await,
    };
    // Not at a hangup, which `nohup` keeps from its program.
    tokio::select! {
        () = asked(SignalKind::interrupt()) => {}
        () = asked(SignalKind::terminate()) => {}
    }
}

#[cfg(not(unix))]
async fn stopped() {
    if tokio::signal::ctrl_c().await.is_err() {
        std::future::pending().await
    }
}

/// AWS's services, or what is in their place.
fn remote() -> Result<Remote, String> {
    let mut remote = Remote::aws().map_err(|error| error.to_string())?;
    if let Some(endpoint) = variable(ENDPOINT) {
        let endpoint = endpoint.to_string_lossy();
        let at = remote.at(&endpoint);
        remote = at.map_err(|_| format!("{ENDPOINT} is no address of this machine"))?;
    }
    if let Some(file) = variable(RECORD) {
        let recorder = Recorder::create(Path::new(&file));
        let failed = |error| format!("{}: {error}", file.display());
        remote = remote.recorded(recorder.map_err(failed)?);
    }
    Ok(remote)
}

/// How long a session's client may not be heard, where a test says.
fn unheard() -> Result<Option<Duration>, String> {
    let Some(seconds) = variable(UNHEARD) else {
        return Ok(None);
    };
    let seconds = seconds.to_str().and_then(|seconds| seconds.parse().ok());
    match seconds {
        Some(seconds) if seconds > 0 => Ok(Some(Duration::from_secs(seconds))),
        _ => Err(format!(
            "{UNHEARD} is no whole number of seconds above zero"
        )),
    }
}

fn tunnels(folder: &Path) -> Tunnels {
    Tunnels::new(folder.join("tunnels"))
}

fn lock(folder: &Path) -> PathBuf {
    folder.join("agent.lock")
}

/// Prints on the standard output, for a command that also fails.
fn print(said: &str) -> Result<(), String> {
    let written = writeln!(io::stdout(), "{said}");
    written.map_err(|error| format!("the output cannot be written: {error}"))
}

/// What another program said, with nothing in it that controls the terminal or begins
/// another line.
fn plain(said: &str) -> String {
    let shown = |c: char| -> String {
        match c {
            '\'' | '"' | '\\' => c.into(),
            _ => c.escape_debug().collect(),
        }
    };
    said.chars().map(shown).collect()
}

/// The time in minutes, the last one begun.
fn minutes(seconds: u64) -> String {
    match seconds.div_ceil(60) {
        1 => "1 minute".into(),
        minutes => format!("{minutes} minutes"),
    }
}

/// The client of whoever is signed in to the broker that a person named.
fn client(broker: &str) -> Result<Client, String> {
    let broker = auth::url(broker);
    let sign_in = auth::sign_in(&broker, &folder()?)?;
    let client = Client::new(&broker, move || {
        let sign_in = sign_in.clone();
        async move { sign_in.access_token().await }
    });
    client.map_err(|error| error.to_string())
}

/// The error, and what to do about it where that is known.
fn advice(error: &Error, broker: &str) -> String {
    match error {
        Error::SignInNeeded(_) => {
            let broker = auth::url(broker);
            let broker = auth::shown(&broker);
            format!("{error}\nTo sign in: zae-tunnel auth login {broker}")
        }
        _ => error.to_string(),
    }
}

/// The folder that everything is kept in.
fn folder() -> Result<PathBuf, String> {
    configuration_folder()
        .ok_or_else(|| format!("no configuration folder is known: set {CONFIG_DIR}"))
}

/// An environment variable that says something.
fn variable(name: &str) -> Option<OsString> {
    env::var_os(name).filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    /// The commands that a part of the top help lists, each with what it says after its
    /// name.
    fn part(heading: &str) -> Vec<(String, String)> {
        let plain = strip(HELP);
        let heading = format!("{heading}:");
        let mut lines = plain.lines().skip_while(|line| *line != heading).skip(1);
        let mut listed = Vec::new();
        while let Some(line) = lines.next().filter(|line| line.starts_with("  ")) {
            let (name, about) = line.trim_start().split_once(' ').unwrap();
            listed.push((name.to_owned(), about.trim_start().to_owned()));
        }
        listed
    }

    /// The text with no escape that styles it.
    fn strip(text: &str) -> String {
        let mut plain = String::new();
        let mut rest = text;
        while let Some((before, after)) = rest.split_once('\x1b') {
            plain.push_str(before);
            rest = after.split_once('m').map_or("", |(_, after)| after);
        }
        plain + rest
    }

    fn shown(command: &clap::Command) -> impl Iterator<Item = &clap::Command> {
        let shown = command.get_subcommands();
        shown.filter(|it| !it.is_hide_set() && it.get_name() != "help")
    }

    #[test]
    fn the_top_help_lists_every_command_in_its_part() {
        let program = Arguments::command();
        let mut tunnels = Vec::new();
        let mut groups = Vec::new();
        for command in shown(&program) {
            let name = command.get_name().to_owned();
            match command.has_subcommands() {
                false => tunnels.push((name, Vec::new())),
                true => groups.push((
                    name,
                    shown(command).map(|it| it.get_name().into()).collect(),
                )),
            }
        }
        let sorted = |mut listed: Vec<(String, Vec<String>)>| {
            listed.sort();
            listed
        };
        let tunnels_listed = part("Tunnels")
            .into_iter()
            .map(|(name, _)| (name, Vec::new()));
        // A group's line ends with its commands.
        let groups_listed = part("Command groups").into_iter().map(|(name, about)| {
            let commands = about.rsplit_once(": ").map_or("", |(_, commands)| commands);
            (name, commands.split(", ").map(str::to_owned).collect())
        });

        assert_eq!(sorted(tunnels_listed.collect()), sorted(tunnels));
        assert_eq!(sorted(groups_listed.collect()), sorted(groups));
    }

    /// Every command, hidden or not, by its full spelling.
    fn every(command: &clap::Command, path: &str, found: &mut Vec<(String, clap::Command)>) {
        for it in command.get_subcommands() {
            let spelled = format!("{path} {}", it.get_name()).trim_start().to_owned();
            every(it, &spelled, found);
            found.push((spelled, it.clone()));
        }
    }

    #[test]
    fn only_list_show_and_auth_whoami_take_json() {
        let mut found = Vec::new();
        every(&Arguments::command(), "", &mut found);
        let mut taking: Vec<String> = found
            .into_iter()
            .filter(|(_, command)| {
                command
                    .get_arguments()
                    .any(|it| it.get_long() == Some("json"))
            })
            .map(|(spelled, _)| spelled)
            .collect();
        taking.sort();
        assert_eq!(taking, ["auth whoami", "list", "show"]);
    }
}
