//! PROTOTYPE. Shape C, "hybrid": what a person types every day is at the top (login,
//! logout, whoami, connect), and what they manage is under a noun (broker, tunnel, box).
//! `connect` takes MAPPING.TUNNEL[:LOCAL], in the order of the public name.
use clap::{Parser, Subcommand};
use cli_surface_prototype::*;

#[derive(Parser)]
#[command(name = "zae-tunnel", bin_name = "zae-tunnel", about = "Reaches a local port on a box through a tunnel in your own AWS account", after_help = ENVIRONMENT)]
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
        #[arg(long)]
        all: bool,
    },
    /// Say which brokers you are signed in to, and which is the default
    Whoami,
    /// Open ports of this machine that lead to mappings, until stopped
    Connect {
        /// As in web.desk, db.desk:5432 or web.desk:0.0.0.0:8080
        #[arg(required = true, value_name = "MAPPING.TUNNEL[:LOCAL]")]
        mappings: Vec<String>,
    },
    /// The brokers this machine knows
    #[command(subcommand)]
    Broker(BrokerC),
    /// Your tunnels at a broker
    #[command(subcommand)]
    Tunnel(Tunnel),
    /// This box: the tunnels registered on it, their mappings and its agent
    #[command(subcommand, name = "box")]
    Box_(BoxC),
}

#[derive(Subcommand)]
enum BrokerC {
    /// List the brokers of this machine
    List,
    /// Make a broker the default
    Use { broker: String },
    /// Give a broker another name
    Rename { old: String, new: String },
}

#[derive(Subcommand)]
enum Tunnel {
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
}

#[derive(Subcommand)]
enum BoxC {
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
    Mapping(Mapping),
    /// Start the agent when you log in, or undo that
    #[command(subcommand)]
    Service(Service),
}

#[derive(Subcommand)]
enum Mapping {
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
        C::Whoami | C::Broker(BrokerC::List) => status(&g),
        C::Connect { mappings } => {
            let parsed: Vec<_> = mappings
                .iter()
                .map(|m| {
                    let (name, local) = match m.split_once(':') {
                        Some((n, l)) => (n, Some(l.to_string())),
                        None => (m.as_str(), None),
                    };
                    let (mp, t) = name.split_once('.').unwrap_or_else(|| {
                        eprintln!("error: `{m}` is not MAPPING.TUNNEL[:LOCAL]");
                        std::process::exit(2)
                    });
                    (t.to_string(), Some(mp.to_string()), local)
                })
                .collect();
            connect(&g, "127.0.0.1", &parsed, false)
        }
        C::Broker(BrokerC::Use { broker }) => use_broker(&broker),
        C::Broker(BrokerC::Rename { old, new }) => rename_broker(&old, &new),
        C::Tunnel(Tunnel::List { all }) => tunnels(&g, all),
        C::Tunnel(Tunnel::New { tunnel }) => new_tunnel(&g, &tunnel),
        C::Tunnel(Tunnel::Delete { tunnel }) => delete_tunnel(&g, &tunnel),
        C::Box_(BoxC::Register) => register(),
        C::Box_(BoxC::Run) => run(),
        C::Box_(BoxC::Unregister { tunnel }) => unregister(&tunnel),
        C::Box_(BoxC::Mapping(Mapping::List { tunnel })) => box_list(tunnel.as_deref()),
        C::Box_(BoxC::Mapping(Mapping::Add { tunnel, name, target, plain_access })) => mapping_add(&tunnel, &name, &target, on(plain_access)),
        C::Box_(BoxC::Mapping(Mapping::Set { tunnel, name, target, plain_access })) => mapping_set(&tunnel, &name, target.as_deref(), on(plain_access)),
        C::Box_(BoxC::Mapping(Mapping::Rm { tunnel, name })) => mapping_remove(&tunnel, &name),
        C::Box_(BoxC::Service(Service::Install)) => service(true),
        C::Box_(BoxC::Service(Service::Uninstall)) => service(false),
    }
}
