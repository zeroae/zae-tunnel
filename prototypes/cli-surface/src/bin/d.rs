//! PROTOTYPE. Shape D: every command at the top, in groups in the help, and a
//! tunnel named [BROKER/]TUNNEL everywhere, as gh names a repository [HOST/]OWNER/REPO.
//! A broker is its host (`tunnel.dev.zeroae.com`) or the name given at login (`home`).
//! There is no --broker: the name carries it, and a bare name is the default broker's.
use clap::{Parser, Subcommand};
use cli_surface_prototype::*;

const AFTER: &str = "A tunnel is named [BROKER/]TUNNEL, as in desk, home/desk or tunnel.dev.zeroae.com/desk.
With no broker it is the default broker's, which `switch` chooses.

Environment:
  ZAE_TUNNEL_BROKER      The broker of a tunnel named with none, in place of the default
  ZAE_TUNNEL_CONFIG_DIR  The folder that sign-ins and tunnels are kept in
  ZAE_TUNNEL_BROWSER     The program run with the address to open";

const HELP: &str = "{about}

{usage-heading} {usage}

\x1b[1;4mTunnels:\x1b[0m
  \x1b[1mlist\x1b[0m        List your tunnels at every broker, and what this machine has: its tunnels and kept connections
  \x1b[1mcreate\x1b[0m      Make a tunnel, and register it on a box with a one-use code
  \x1b[1mdelete\x1b[0m      Remove a tunnel

\x1b[1;4mMappings:\x1b[0m
  \x1b[1mconnect\x1b[0m     Open ports of this machine that lead to a tunnel's mappings
  \x1b[1mdisconnect\x1b[0m  Keep a mapping connected no more
  \x1b[1mmap\x1b[0m         Add a mapping to a tunnel, or change one
  \x1b[1munmap\x1b[0m       Remove a mapping
  \x1b[1mallow\x1b[0m       On a tunnel's box: let its owner map a target from elsewhere

\x1b[1;4mSign-in:\x1b[0m
  \x1b[1mlogin\x1b[0m       Sign in to a broker through your browser
  \x1b[1mlogout\x1b[0m      Sign out of a broker
  \x1b[1mwhoami\x1b[0m      List the brokers of this machine, and who is signed in to each
  \x1b[1mswitch\x1b[0m      Make a broker the default

\x1b[1;4mThe agent of this machine:\x1b[0m
  \x1b[1mrun\x1b[0m         Run what this machine has, until stopped: its kept connections and the tunnels registered on it
  \x1b[1minstall\x1b[0m     Start the agent now, and whenever this machine starts your user session
  \x1b[1muninstall\x1b[0m   Stop the agent that `install` started, and remove all that it set

\x1b[1;4mOptions:\x1b[0m
{options}

{after-help}";

#[derive(Parser)]
#[command(name = "zae-tunnel", bin_name = "zae-tunnel", about = "Reaches a local port on a box through a tunnel in your own AWS account", help_template = HELP, after_help = AFTER)]
struct Cli {
    /// Print what a command finds as JSON
    #[arg(long, global = true)]
    json: bool,
    /// Say more of what is done
    #[arg(short, long, global = true)]
    verbose: bool,
    #[command(subcommand)]
    c: C,
}

#[derive(Subcommand)]
enum C {
    /// Sign in to a broker through your browser
    Login {
        /// The broker's host or URL, as in tunnel.example.com. Without it: the default broker, again
        broker: Option<String>,
        /// A shorter name for the broker on this machine, to use in place of its host
        #[arg(long)]
        name: Option<String>,
    },
    /// Sign out of a broker
    Logout {
        /// [default: the default broker]
        broker: Option<String>,
        /// Sign out of every broker
        #[arg(long)]
        all: bool,
    },
    /// List the brokers of this machine, and who is signed in to each
    Whoami,
    /// Make a broker the default: a tunnel named with no broker is one of its
    Switch { broker: String },
    /// List your tunnels at every broker, and what this machine has: its tunnels and kept connections
    List {
        /// Of this broker alone
        broker: Option<String>,
    },
    /// Make a tunnel, and register it on a box with a one-use code
    #[command(long_about = "Make a tunnel, and register it on a box with a one-use code

Signed in, `create NAME` makes the tunnel and prints the code that registers it on a box, and
`create NAME --here` registers it on this machine at once, with no code to carry.
Not signed in, or with --code, it asks for such a code and registers its tunnel on this machine:
the code says which tunnel and which broker. The code is not shown as it is pasted, and where
the standard input is no terminal its first line is the code.")]
    Create {
        /// Needed when signed in. A code already names its tunnel
        #[arg(value_name = "[BROKER/]TUNNEL")]
        tunnel: Option<String>,
        /// Register it on this machine at once, in place of printing a code for another
        #[arg(long, conflicts_with = "code")]
        here: bool,
        /// Ask for a code and register its tunnel on this machine, though signed in
        #[arg(long)]
        code: bool,
    },
    /// Remove a tunnel: its sessions end, its box serves it no more, and its name is free
    #[command(long_about = "Remove a tunnel: its sessions end, its box serves it no more, and its name is free

On the box that the tunnel is registered on, this needs no sign-in: the box tells its broker
and removes its keys. Anywhere else it asks the tunnel's broker, as you, and the box stops.")]
    Delete {
        #[arg(value_name = "[BROKER/]TUNNEL")]
        tunnel: String,
    },
    /// Open ports of this machine that lead to a tunnel's mappings, until stopped
    Connect {
        #[arg(value_name = "[BROKER/]TUNNEL")]
        tunnel: String,
        /// MAPPING, or MAPPING:PORT for a port of your choice. None: every mapping
        #[arg(value_name = "MAPPING[:PORT]")]
        mappings: Vec<String>,
        /// The address to listen at
        #[arg(long, default_value = "127.0.0.1")]
        address: String,
        /// The most bytes a second to send to the box, over all connections together
        #[arg(long, value_name = "BYTES")]
        rate_cap: Option<u64>,
        /// Keep them connected from now on: the agent opens them whenever it runs. Each needs a port
        #[arg(long)]
        keep: bool,
    },
    /// Keep a mapping connected no more
    Disconnect {
        #[arg(value_name = "[BROKER/]TUNNEL")]
        tunnel: String,
        /// None: every kept mapping of the tunnel
        mappings: Vec<String>,
    },
    /// Run what this machine has, until stopped: its kept connections and the tunnels registered on it
    Run,
    /// Start the agent now, and whenever this machine starts your user session
    Install,
    /// Stop the agent that `install` started, and remove all that it set
    Uninstall,
    /// Add a mapping to a tunnel, or change one: at once on the tunnel's box, through the broker from elsewhere
    #[command(long_about = "Add a mapping to a tunnel, or change one

On the box that the tunnel is registered on, this changes the box at once, and needs no sign-in.
Anywhere else it asks the tunnel's broker, as you, and the box takes only a target that someone
there allowed with `allow`. Plain access can be changed on the box alone.")]
    Map {
        #[arg(value_name = "[BROKER/]TUNNEL")]
        tunnel: String,
        name: String,
        /// Where it leads on the box, as in 8080 or 192.168.1.10:22. Needed for a new mapping
        target: Option<String>,
        /// Let a plain session reach it, with no encryption and no grant. On the box alone
        #[arg(long, value_name = "on|off")]
        plain_access: Option<Switch>,
    },
    /// Remove a mapping: at once on the tunnel's box, through the broker from elsewhere
    Unmap {
        #[arg(value_name = "[BROKER/]TUNNEL")]
        tunnel: String,
        name: String,
    },
    /// On a tunnel's box: let its owner map a target of this box from elsewhere, or no longer
    Allow {
        #[arg(value_name = "[BROKER/]TUNNEL")]
        tunnel: String,
        /// As in 8080 or 192.168.1.10:22
        target: String,
        /// Take the target off the list instead
        #[arg(long)]
        remove: bool,
    },
}

fn main() {
    let Cli { json, verbose, c } = Cli::parse();
    let at = |broker: Option<String>| Globals { broker, json, verbose };
    match c {
        C::Login { broker: Some(b), name } => {
            let url = if b.starts_with("https://") { b } else { format!("https://{b}") };
            println!("would: open the browser to sign in to {url}");
            match name {
                Some(n) => println!("would: keep the sign-in. Its tunnels are {n}/TUNNEL, or {}/TUNNEL", url.trim_start_matches("https://")),
                None => println!("would: keep the sign-in. Its tunnels are {}/TUNNEL", url.trim_start_matches("https://")),
            }
            println!("       (the default broker stays as it is; a first broker would become the default)");
        }
        C::Login { broker: None, name } => login(&at(None), None, name.as_deref(), false),
        C::Logout { broker, all } => logout(&at(broker), all),
        C::Whoami => status_fq(),
        C::Switch { broker } => use_broker(&broker),
        C::List { broker } => {
            tunnels_fq(broker.as_deref());
            println!("\nRegistered on this machine:");
            box_list_fq()
        }
        C::Create { tunnel, here, code } => {
            let signed_out = std::env::var("FAKE_SIGNED_OUT").is_ok();
            if code || signed_out {
                if signed_out {
                    println!("[not signed in to any broker on this machine: asking for a registration code]");
                }
                println!("Registration code: (not shown as pasted)");
                println!("would: register the tunnel that the code names on this machine, at the broker that the code names");
                println!("       no sign-in is needed. Next: `zae-tunnel map TUNNEL web 8080`, then `zae-tunnel run`");
                return;
            }
            let Some(tunnel) = tunnel else {
                eprintln!("error: say what to call the tunnel, as in `create desk`, or `create --code` to register one from its code");
                std::process::exit(2)
            };
            let (b, t) = qualified(&tunnel);
            let g = at(b);
            if here {
                println!("would: ask the broker (as below) for a tunnel named `{t}`, and register it on this machine at once");
                println!("       no code is shown. Next: `zae-tunnel map {t} web 8080`, then `zae-tunnel run`");
                whoami_fq(&g);
            } else {
                new_tunnel(&g, &t)
            }
        }
        C::Delete { tunnel } => match cli_surface_prototype::here(&tunnel) {
            Err(()) => std::process::exit(1),
            Ok(Some(full)) => {
                println!("[{full} is registered on this machine: removing it from here, with no sign-in]");
                println!("Removing tunnel `{full}`.");
                println!("would: tell its broker, which ends its sessions and frees its name, then remove its keys from this machine");
            }
            Ok(None) => {
                let (b, t) = qualified(&tunnel);
                println!("[{tunnel} is not registered on this machine: asking its broker]");
                delete_tunnel(&at(b), &t)
            }
        },
        C::Connect { tunnel, mappings, address, keep, rate_cap: _ } => {
            let (b, tunnel) = qualified(&tunnel);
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
            if keep && parsed.iter().any(|p| p.2.is_none()) {
                eprintln!("error: a kept connection needs a port of its own, as in `connect {tunnel} db:5432 --keep`");
                std::process::exit(2);
            }
            connect(&at(b), &address, &parsed);
            if keep {
                println!("would: save those, so that the agent of this machine opens them whenever it runs,");
                println!("       and end a session that carried nothing for a while");
                println!("       (is the agent installed? `zae-tunnel install`)");
            }
        }
        C::Disconnect { tunnel, mappings } => {
            let which = if mappings.is_empty() { "every kept mapping".to_string() } else { mappings.join(", ") };
            println!("would: keep {which} of `{tunnel}` connected no more, and close its port");
        }
        C::Run => {
            println!("would: run until stopped, as the agent of this machine:\n");
            println!("Kept connections:");
            kept();
            println!("\nTunnels registered on this machine:");
            box_list_fq()
        }
        C::Install => service(true),
        C::Uninstall => service(false),
        C::Map { tunnel, name, target, plain_access } => match here(&tunnel) {
            Err(()) => std::process::exit(1),
            Ok(Some(full)) => {
                println!("[{full} is registered on this machine: changing it here, with no broker]");
                match target {
                    Some(t) => println!("would: lead mapping `{name}` of `{full}` to {t}{} adding it if new", plain(plain_access)),
                    None => println!("would: change mapping `{name}` of `{full}`{}", plain(plain_access).trim_end_matches(',')),
                }
            }
            Ok(None) => {
                if plain_access.is_some() {
                    eprintln!("error: plain access is changed on the tunnel's box alone, and `{tunnel}` is not registered on this machine");
                    std::process::exit(1);
                }
                let Some(target) = target else {
                    eprintln!("error: say where the mapping leads, as in `map {tunnel} {name} 8080`");
                    std::process::exit(2)
                };
                let (b, t) = qualified(&tunnel);
                println!("[{tunnel} is not registered on this machine: asking its broker]");
                new_mapping_remote(&at(b), &t, &name, &target)
            }
        },
        C::Unmap { tunnel, name } => match here(&tunnel) {
            Err(()) => std::process::exit(1),
            Ok(Some(full)) => {
                println!("[{full} is registered on this machine: changing it here, with no broker]");
                println!("would: remove mapping `{name}` from `{full}`");
            }
            Ok(None) => {
                let (b, t) = qualified(&tunnel);
                println!("[{tunnel} is not registered on this machine: asking its broker]");
                remove_mapping_remote(&at(b), &t, &name)
            }
        },
        C::Allow { tunnel, target, remove } => match here(&tunnel) {
            Err(()) => std::process::exit(1),
            Ok(Some(full)) if remove => println!("would: no longer let the owner of `{full}` map {target} from elsewhere"),
            Ok(Some(full)) => println!("would: let the owner of `{full}` map {target} from elsewhere"),
            Ok(None) => {
                eprintln!("error: `{tunnel}` is not registered on this machine. Only someone at a tunnel's box says what may be mapped from elsewhere");
                std::process::exit(1)
            }
        },
    }
}

fn plain(s: Option<Switch>) -> &'static str {
    match on(s) {
        Some(true) => ", with plain access ON,",
        Some(false) => ", with plain access off,",
        None => "",
    }
}
