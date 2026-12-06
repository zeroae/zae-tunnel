//! PROTOTYPE. Shape A, "flat": every command at the top, as ngrok and tailscale have them,
//! in two groups in the help. `connect` takes ssh's `-L` order: [LOCAL:]TUNNEL/MAPPING.
use clap::{Parser, Subcommand};
use cli_surface_prototype::*;

const HELP: &str = "{about}

Usage: {usage}

Anywhere:
  login       Sign in to a broker through your browser, and give it a name here
  logout      Sign out of a broker
  status      List the brokers of this machine, and who is signed in to each
  use         Make a broker the default
  list        List your tunnels and their mappings
  new         Make a tunnel, and print the code that registers it on a box
  delete      Remove a tunnel of yours
  connect     Open ports of this machine that lead to mappings, until stopped

On the box:
  register    Register a tunnel on this box with a one-use code
  run         Run the tunnels registered on this box, until stopped
  unregister  Remove a tunnel from this box
  map         Decide what the tunnels of this box lead to: list, add, set, rm
  service     Start the agent when you log in, or undo that: install, uninstall

Options:
{options}

{after-help}";

#[derive(Parser)]
#[command(name = "zae-tunnel", bin_name = "zae-tunnel", about = "Reaches a local port on a box through a tunnel in your own AWS account", help_template = HELP, after_help = ENVIRONMENT)]
struct Cli {
    #[command(flatten)]
    g: Globals,
    #[command(subcommand)]
    c: C,
}

#[derive(Subcommand)]
enum C {
    /// Sign in to a broker through your browser, and give it a name here
    Login {
        /// The broker's URL. Without it: sign in again to the chosen broker
        url: Option<String>,
        /// What to call the broker on this machine [default: the first label of its host]
        #[arg(long)]
        name: Option<String>,
        /// Make it the default broker
        #[arg(long)]
        default: bool,
    },
    /// Sign out of a broker
    Logout {
        /// Sign out of every broker
        #[arg(long)]
        all: bool,
    },
    /// List the brokers of this machine, and who is signed in to each
    Status,
    /// Make a broker the default
    Use { broker: String },
    /// List your tunnels and their mappings
    List {
        /// Of every broker
        #[arg(long)]
        all: bool,
    },
    /// Make a tunnel, and print the code that registers it on a box
    New { tunnel: String },
    /// Remove a tunnel of yours: its sessions end, and its box serves it no more
    Delete { tunnel: String },
    /// Open ports of this machine that lead to mappings, until stopped
    Connect {
        /// [LOCAL:]TUNNEL/MAPPING, as in desk/web, 5432:desk/db or 0.0.0.0:8080:desk/web
        #[arg(required = true, value_name = "[LOCAL:]TUNNEL/MAPPING")]
        mappings: Vec<String>,
    },
    /// Register a tunnel on this box with a one-use code, which it asks for
    Register,
    /// Run the tunnels registered on this box, until stopped
    Run,
    /// Remove a tunnel from this box, through its broker
    Unregister {
        /// TUNNEL, or TUNNEL@BROKER where two share a name
        tunnel: String,
    },
    /// Decide what the tunnels of this box lead to
    #[command(subcommand)]
    Map(Map),
    /// Start the agent when you log in, or undo that
    #[command(subcommand)]
    Service(Service),
}

#[derive(Subcommand)]
enum Map {
    /// List the tunnels of this box and their mappings
    List { tunnel: Option<String> },
    /// Add a mapping to a tunnel of this box
    Add {
        tunnel: String,
        name: String,
        target: String,
        #[arg(long, value_name = "on|off")]
        plain_access: Option<Switch>,
    },
    /// Change a mapping's target, or its plain access
    Set {
        tunnel: String,
        name: String,
        target: Option<String>,
        #[arg(long, value_name = "on|off")]
        plain_access: Option<Switch>,
    },
    /// Remove a mapping
    Rm { tunnel: String, name: String },
}

#[derive(Subcommand)]
enum Service {
    Install,
    Uninstall,
}

fn main() {
    let Cli { g, c } = Cli::parse();
    match c {
        C::Login { url, name, default } => login(&g, url.as_deref(), name.as_deref(), default),
        C::Logout { all } => logout(&g, all),
        C::Status => status(&g),
        C::Use { broker } => use_broker(&broker),
        C::List { all } => tunnels(&g, all),
        C::New { tunnel } => new_tunnel(&g, &tunnel),
        C::Delete { tunnel } => delete_tunnel(&g, &tunnel),
        C::Connect { mappings } => {
            let parsed: Vec<_> = mappings
                .iter()
                .map(|m| {
                    let (local, rest) = match m.rsplit_once(':') {
                        Some((l, r)) => (Some(l.to_string()), r),
                        None => (None, m.as_str()),
                    };
                    let (t, mp) = rest.split_once('/').unwrap_or_else(|| {
                        eprintln!("error: `{m}` is not [LOCAL:]TUNNEL/MAPPING");
                        std::process::exit(2)
                    });
                    (t.to_string(), Some(mp.to_string()), local)
                })
                .collect();
            connect(&g, "127.0.0.1", &parsed, false)
        }
        C::Register => register(),
        C::Run => run(),
        C::Unregister { tunnel } => unregister(&tunnel),
        C::Map(Map::List { tunnel }) => box_list(tunnel.as_deref()),
        C::Map(Map::Add { tunnel, name, target, plain_access }) => mapping_add(&tunnel, &name, &target, on(plain_access)),
        C::Map(Map::Set { tunnel, name, target, plain_access }) => mapping_set(&tunnel, &name, target.as_deref(), on(plain_access)),
        C::Map(Map::Rm { tunnel, name }) => mapping_remove(&tunnel, &name),
        C::Service(Service::Install) => service(true),
        C::Service(Service::Uninstall) => service(false),
    }
}
