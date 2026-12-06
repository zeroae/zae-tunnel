//! PROTOTYPE. Shape B, "nouns": every command is a noun and a verb, as gh and kubectl have
//! them. `connect` is `tunnel connect TUNNEL [MAPPING[:LOCAL]]...`: one tunnel a process,
//! and every mapping of it where none is named.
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
    /// Sign in to brokers and out of them
    #[command(subcommand)]
    Auth(Auth),
    /// The brokers this machine knows, and which is the default
    #[command(subcommand)]
    Broker(BrokerC),
    /// Your tunnels at a broker: list, make, remove and connect to them
    #[command(subcommand)]
    Tunnel(Tunnel),
    /// This box: the tunnels registered on it, their mappings and its agent
    #[command(subcommand, name = "box")]
    Box_(BoxC),
}

#[derive(Subcommand)]
enum Auth {
    /// Sign in to a broker through your browser
    Login {
        /// The broker's URL. Without it: sign in again to the chosen broker
        url: Option<String>,
        /// What to call the broker on this machine [default: the first label of its host]
        #[arg(long)]
        name: Option<String>,
    },
    /// Sign out of a broker
    Logout {
        #[arg(long)]
        all: bool,
    },
    /// Say who is signed in to each broker
    Status,
}

#[derive(Subcommand)]
enum BrokerC {
    /// List the brokers of this machine
    List,
    /// Make a broker the default
    Use { broker: String },
    /// Give a broker another name
    Rename { old: String, new: String },
    /// Sign out of a broker and forget it
    Remove { broker: String },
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
    Create { tunnel: String },
    /// Remove a tunnel of yours: its sessions end, and its box serves it no more
    Delete { tunnel: String },
    /// Open ports of this machine that lead to a tunnel's mappings, until stopped
    Connect {
        tunnel: String,
        /// MAPPING, or MAPPING:PORT for a port of your choice. None: every mapping
        #[arg(value_name = "MAPPING[:PORT]")]
        mappings: Vec<String>,
        /// The address to listen at
        #[arg(long, default_value = "127.0.0.1")]
        address: String,
    },
}

#[derive(Subcommand)]
enum BoxC {
    /// Register a tunnel on this box with a one-use code, which it asks for
    Register,
    /// Run the tunnels registered on this box, until stopped
    Run,
    /// List the tunnels of this box and their mappings
    List { tunnel: Option<String> },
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
    Remove { tunnel: String, name: String },
}

#[derive(Subcommand)]
enum Service {
    Install,
    Uninstall,
}

fn main() {
    let Cli { g, c } = Cli::parse();
    match c {
        C::Auth(Auth::Login { url, name }) => login(&g, url.as_deref(), name.as_deref(), false),
        C::Auth(Auth::Logout { all }) => logout(&g, all),
        C::Auth(Auth::Status) | C::Broker(BrokerC::List) => status(&g),
        C::Broker(BrokerC::Use { broker }) => use_broker(&broker),
        C::Broker(BrokerC::Rename { old, new }) => rename_broker(&old, &new),
        C::Broker(BrokerC::Remove { broker }) => forget_broker(&broker),
        C::Tunnel(Tunnel::List { all }) => tunnels(&g, all),
        C::Tunnel(Tunnel::Create { tunnel }) => new_tunnel(&g, &tunnel),
        C::Tunnel(Tunnel::Delete { tunnel }) => delete_tunnel(&g, &tunnel),
        C::Tunnel(Tunnel::Connect { tunnel, mappings, address }) => {
            let parsed: Vec<_> = if mappings.is_empty() {
                vec![(tunnel.clone(), None, None)]
            } else {
                mappings
                    .iter()
                    .map(|m| match m.split_once(':') {
                        Some((m, p)) => (tunnel.clone(), Some(m.to_string()), Some(p.to_string())),
                        None => (tunnel.clone(), Some(m.clone()), None),
                    })
                    .collect()
            };
            connect(&g, &address, &parsed, false)
        }
        C::Box_(BoxC::Register) => register(),
        C::Box_(BoxC::Run) => run(),
        C::Box_(BoxC::List { tunnel }) => box_list(tunnel.as_deref()),
        C::Box_(BoxC::Unregister { tunnel }) => unregister(&tunnel),
        C::Box_(BoxC::Mapping(Mapping::Add { tunnel, name, target, plain_access })) => mapping_add(&tunnel, &name, &target, on(plain_access)),
        C::Box_(BoxC::Mapping(Mapping::Set { tunnel, name, target, plain_access })) => mapping_set(&tunnel, &name, target.as_deref(), on(plain_access)),
        C::Box_(BoxC::Mapping(Mapping::Remove { tunnel, name })) => mapping_remove(&tunnel, &name),
        C::Box_(BoxC::Service(Service::Install)) => service(true),
        C::Box_(BoxC::Service(Service::Uninstall)) => service(false),
    }
}
