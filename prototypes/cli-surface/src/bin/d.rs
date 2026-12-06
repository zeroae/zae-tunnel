//! PROTOTYPE. Shape D: every command at the top, in groups in the help, and a
//! tunnel named [BROKER/]TUNNEL everywhere, as gh names a repository [HOST/]OWNER/REPO.
//! A broker is its host (`tunnel.dev.zeroae.com`) or the name given at login (`home`).
//! There is no --broker: the name carries it, and a bare name is the default broker's.
use clap::{Parser, Subcommand};
use cli_surface_prototype::*;

const AFTER: &str = "A tunnel is named [BROKER/]TUNNEL, as in desk, home/desk or tunnel.dev.zeroae.com/desk.
With no broker it is the default broker's, which `switch` chooses. On a machine that nobody
is signed in on, it is the one tunnel of that name registered there.

Environment:
  ZAE_TUNNEL_BROKER      The broker of a tunnel named with none, in place of the default
  ZAE_TUNNEL_CONFIG_DIR  The folder that sign-ins and tunnels are kept in
  ZAE_TUNNEL_BROWSER     The program run with the address to open";

const HELP: &str = "{about}

{usage-heading} {usage}

\x1b[1;4mTunnels:\x1b[0m
  \x1b[1mlist\x1b[0m        List your tunnels at every broker, and those registered on this machine
  \x1b[1mshow\x1b[0m        Show one tunnel in full: its mappings, their targets and what listens here
  \x1b[1mcreate\x1b[0m      Make a tunnel, and register it on a box with a one-use code
  \x1b[1mdelete\x1b[0m      Remove a tunnel

\x1b[1;4mMappings:\x1b[0m
  \x1b[1mconnect\x1b[0m     Open ports of this machine that lead to a tunnel's mappings
  \x1b[1mdisconnect\x1b[0m  Forget a saved listener, and close its port
  \x1b[1mmap\x1b[0m         Add a mapping to a tunnel, or change one
  \x1b[1munmap\x1b[0m       Remove a mapping
  \x1b[1mallow\x1b[0m       On a tunnel's box: let its owner map a target from elsewhere
  \x1b[1mdisallow\x1b[0m    On a tunnel's box: let its owner map that target no more

\x1b[1;4mSign-in:\x1b[0m
  \x1b[1mlogin\x1b[0m       Sign in to a broker through your browser
  \x1b[1mlogout\x1b[0m      Sign out of a broker
  \x1b[1mwhoami\x1b[0m      List the brokers of this machine, and who is signed in to each
  \x1b[1mswitch\x1b[0m      Make a broker the default

\x1b[1;4mThe agent of this machine:\x1b[0m
  \x1b[1mrun\x1b[0m         Run what this machine has, until stopped: its saved listeners and the tunnels registered on it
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
    /// List your tunnels at every broker, and those registered on this machine
    List {
        /// Of this broker alone
        broker: Option<String>,
    },
    /// Show one tunnel in full: its mappings, their targets and what listens here
    Show {
        #[arg(value_name = "[BROKER/]TUNNEL")]
        tunnel: String,
    },
    /// Make a tunnel, and register it on a box with a one-use code
    #[command(long_about = "Make a tunnel, and register it on a box with a one-use code

With a name, it makes the tunnel, as you: `create NAME` prints the code that registers it on a
box, and `create NAME --here` registers it on this machine at once, with no code to carry.
With no name, it asks for such a code and registers its tunnel on this machine, with no
sign-in: the code says which tunnel and which broker. The code is not shown as it is pasted,
and where the standard input is no terminal its first line is the code.")]
    Create {
        /// The tunnel to make. Without it: ask for a code, which names its tunnel
        #[arg(value_name = "[BROKER/]TUNNEL")]
        tunnel: Option<String>,
        /// Register it on this machine at once, in place of printing a code for another
        #[arg(long, requires = "tunnel")]
        here: bool,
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
        /// Save them as listeners that the agent of this machine opens whenever it runs, and return. Each needs a port
        #[arg(long)]
        save: bool,
    },
    /// Forget a saved listener, and close its port
    Disconnect {
        #[arg(value_name = "[BROKER/]TUNNEL")]
        tunnel: String,
        /// None: every saved listener of the tunnel
        mappings: Vec<String>,
    },
    /// Run what this machine has, until stopped: its saved listeners and the tunnels registered on it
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
    },
    /// On a tunnel's box: let its owner map that target from elsewhere no more
    Disallow {
        #[arg(value_name = "[BROKER/]TUNNEL")]
        tunnel: String,
        target: String,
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
        C::List { broker } => list_short(broker.as_deref()),
        C::Show { tunnel } => show(&tunnel),
        C::Create { tunnel, here } => {
            let Some(tunnel) = tunnel else {
                println!("Registration code: (not shown as pasted)");
                println!("would: register the tunnel that the code names on this machine, at the broker that the code names");
                println!("       no sign-in is needed. Next: `zae-tunnel map TUNNEL web 8080`, then `zae-tunnel run`");
                return;
            };
            if signed_out() {
                eprintln!("error: sign-in needed: making a tunnel takes a sign-in. `zae-tunnel login BROKER` first,");
                eprintln!("       or, with a code that someone made for this machine, `zae-tunnel create` alone");
                std::process::exit(1);
            }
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
        C::Delete { tunnel } => match here(&tunnel) {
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
        C::Connect { tunnel, mappings, address, save, rate_cap: _ } => {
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
            if save && parsed.iter().any(|p| p.2.is_none()) {
                eprintln!("error: a saved listener needs a port of its own, as in `connect {tunnel} db:5432 --save`");
                std::process::exit(2);
            }
            connect(&at(b), &address, &parsed, save);
        }
        C::Disconnect { tunnel, mappings } => {
            let which = if mappings.is_empty() { "every mapping".to_string() } else { mappings.join(", ") };
            println!("would: forget the saved listener of {which} of `{tunnel}`, and close its port");
        }
        C::Run => {
            println!("would: run until stopped, as the agent of this machine:\n");
            println!("Saved listeners:");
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
        C::Allow { tunnel, target } => match here(&tunnel) {
            Err(()) => std::process::exit(1),
            Ok(Some(full)) => println!("would: let the owner of `{full}` map {target} from elsewhere"),
            Ok(None) => not_here(&tunnel),
        },
        C::Disallow { tunnel, target } => match here(&tunnel) {
            Err(()) => std::process::exit(1),
            Ok(Some(full)) => println!("would: let the owner of `{full}` map {target} from elsewhere no more"),
            Ok(None) => not_here(&tunnel),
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

fn not_here(tunnel: &str) {
    eprintln!("error: `{tunnel}` is not registered on this machine. Only someone at a tunnel's box says what may be mapped from elsewhere");
    std::process::exit(1)
}
