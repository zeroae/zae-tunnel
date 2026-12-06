//! PROTOTYPE. Shape D: every command at the top, in groups in the help, and a
//! tunnel named [BROKER/]TUNNEL everywhere, as gh names a repository [HOST/]OWNER/REPO.
//! A broker is its host (`tunnel.dev.zeroae.com`), and has no other name.
//! There is no --broker: the name carries it, and a bare name is the default broker's.
use crate::*;
use clap::{CommandFactory, Parser, Subcommand};

pub const AFTER: &str = "A tunnel is named [BROKER/]TUNNEL, as in desk or tunnel.dev.zeroae.com/desk.
With no broker it is the default broker's, which `switch` chooses. On a machine that nobody
is signed in on, it is the one tunnel of that name registered there.

Environment:
  ZAE_TUNNEL_CONFIG_DIR  The folder that sign-ins and tunnels are kept in
  ZAE_TUNNEL_BROWSER     The program run with the address to open";

pub const HELP: &str = "{about}

{usage-heading} {usage}

\x1b[1;4mTunnels:\x1b[0m
  \x1b[1mlist\x1b[0m        List your tunnels at every broker, and those registered on this machine
  \x1b[1mshow\x1b[0m        Show one tunnel in full: its services, their targets and what listens here
  \x1b[1mcreate\x1b[0m      Make a tunnel, and register it on a box with a one-use code
  \x1b[1mdelete\x1b[0m      Remove a tunnel

\x1b[1;4mServices:\x1b[0m
  \x1b[1mconnect\x1b[0m     Open ports of this machine that lead to a tunnel's services
  \x1b[1mdisconnect\x1b[0m  Forget a saved listener, and close its port
  \x1b[1mexpose\x1b[0m      Add a service to a tunnel, or change one
  \x1b[1munexpose\x1b[0m    Remove a service
  \x1b[1mallow\x1b[0m       On a tunnel's box: let its owner expose a target from elsewhere
  \x1b[1mdisallow\x1b[0m    On a tunnel's box: let its owner expose that target no more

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
    /// Show one tunnel in full: its services, their targets and what listens here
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
    /// Open ports of this machine that lead to a tunnel's services, until stopped
    Connect {
        #[arg(value_name = "[BROKER/]TUNNEL")]
        tunnel: String,
        /// SERVICE, or SERVICE:PORT for a port of your choice. None: every service
        #[arg(value_name = "SERVICE[:PORT]")]
        services: Vec<String>,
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
        services: Vec<String>,
    },
    /// Run what this machine has, until stopped: its saved listeners and the tunnels registered on it
    Run,
    /// Start the agent now, and whenever this machine starts your user session
    Install,
    /// Stop the agent that `install` started, and remove all that it set
    Uninstall,
    /// Add a service to a tunnel, or change one: at once on the tunnel's box, through the broker from elsewhere
    #[command(long_about = "Add a service to a tunnel, or change one

On the box that the tunnel is registered on, this changes the box at once, and needs no sign-in.
Anywhere else it asks the tunnel's broker, as you, and the box takes only a target that someone
there allowed with `allow`. Plain access can be changed on the box alone.")]
    Expose {
        #[arg(value_name = "[BROKER/]TUNNEL")]
        tunnel: String,
        name: String,
        /// Where it leads on the box, as in 8080 or 192.168.1.10:22. Needed for a new service
        target: Option<String>,
        /// Let a plain session reach it, with no encryption and no grant. On the box alone
        #[arg(long, value_name = "on|off")]
        plain_access: Option<Switch>,
        /// Shape G's `service add` (new) and `service set` (change)
        #[arg(long, hide = true, value_parser = ["new", "change"])]
        only: Option<String>,
    },
    /// Say whether the agent runs and is installed, what it is set to, and what it serves
    Status,
    /// Change a setting of the agent, which it takes up at once
    Set {
        /// The most bytes a second that this machine's agent sends to a client, in each session, or `off`
        #[arg(long, value_name = "BYTES|off", required = true)]
        rate_cap: String,
    },
    /// Remove a service: at once on the tunnel's box, through the broker from elsewhere
    Unexpose {
        #[arg(value_name = "[BROKER/]TUNNEL")]
        tunnel: String,
        name: String,
    },
    /// On a tunnel's box: let its owner expose a target of this box from elsewhere, or no longer
    Allow {
        #[arg(value_name = "[BROKER/]TUNNEL")]
        tunnel: String,
        /// As in 8080 or 192.168.1.10:22
        target: String,
    },
    /// On a tunnel's box: let its owner expose that target from elsewhere no more
    Disallow {
        #[arg(value_name = "[BROKER/]TUNNEL")]
        tunnel: String,
        target: String,
    },
}

pub fn command() -> clap::Command {
    Cli::command()
}

pub fn run(args: Vec<String>) {
    NO_BROKER_VARIABLE.store(true, std::sync::atomic::Ordering::Relaxed);
    let Cli { json, verbose, c } = Cli::parse_from(args);
    let at = |broker: Option<String>| Globals { broker, json, verbose };
    match c {
        C::Login { broker: Some(b) } => {
            let url = if b.starts_with("https://") { b } else { format!("https://{b}") };
            println!("would: open the browser to sign in to {url}");
            println!("would: keep the sign-in. Its tunnels are {}/TUNNEL", url.trim_start_matches("https://"));
            if no_default() {
                println!("would: make it the default broker, since there is none");
            } else {
                println!("       (the default broker stays as it is; a first broker would become the default)");
            }
        }
        C::Login { broker: None } => login(&at(None), None, None, false),
        C::Logout { all: true, .. } => println!("would: revoke and remove the sign-in to every broker of this machine"),
        C::Logout { broker, .. } => {
            if broker.is_none() && no_default() {
                login(&at(None), None, None, false); // fails as any command with no broker named
            }
            let b = find_broker(broker.as_deref());
            println!("would: revoke and remove the sign-in to {b}");
            if broker.is_none() || b == "tunnel.dev.zeroae.com" {
                println!("       it was the default broker, and there is none now: a bare name fails until `{} BROKER`,", says("switch"));
                println!("       or until the next sign-in, whose broker becomes the default");
                println!("       its tunnels registered on this machine go on, and are named in full");
            }
        }
        C::Whoami => status_fq(),
        C::Switch { broker } => use_broker(&broker),
        C::List { broker } => list_short(broker.as_deref()),
        C::Show { tunnel } => {
            if no_default() && !tunnel.contains('/') && here(&tunnel).is_err() {
                std::process::exit(1)
            }
            show(&tunnel)
        }
        C::Create { tunnel, here } => {
            let Some(tunnel) = tunnel else {
                println!("Registration code: (not shown as pasted)");
                println!("would: register the tunnel that the code names on this machine, at the broker that the code names");
                println!("       no sign-in is needed. Next: `{} TUNNEL web 8080`, then `{}`", says("expose"), says("run"));
                return;
            };
            if signed_out() {
                eprintln!("error: sign-in needed: making a tunnel takes a sign-in. `{} BROKER` first,", says("login"));
                eprintln!("       or, with a code that someone made for this machine, `zae-tunnel create` alone");
                std::process::exit(1);
            }
            let (b, t) = qualified(&tunnel);
            let g = at(b);
            if here {
                println!("would: ask the broker (as below) for a tunnel named `{t}`, and register it on this machine at once");
                println!("       no code is shown. Next: `{} {t} web 8080`, then `{}`", says("expose"), says("run"));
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
        C::Connect { tunnel, services, address, save, rate_cap: _ } => {
            let (b, tunnel) = qualified(&tunnel);
            let parsed: Vec<_> = if services.is_empty() {
                vec![(tunnel.clone(), None, None)]
            } else {
                services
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
        C::Disconnect { tunnel, services } => {
            let which = if services.is_empty() { "every service".to_string() } else { services.join(", ") };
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
        C::Status => {
            println!("The agent of this machine");
            println!("  running:    yes, since 09:14 today, started at login");
            println!("  installed:  yes (`agent uninstall` removes it)");
            println!("  rate cap:   1000000 bytes a second to a client, in each session (`agent set --rate-cap`)\n");
            println!("Saved listeners:");
            kept();
            println!("\nTunnels registered on this machine:");
            box_list_fq()
        }
        C::Set { rate_cap } => {
            if rate_cap == "off" {
                println!("would: let the agent of this machine send with no rate cap, from now on and in the sessions that are open");
            } else {
                println!("would: have the agent of this machine send at most {rate_cap} bytes a second to a client, in each session,");
                println!("       from now on and in the sessions that are open");
            }
        }
        C::Expose { tunnel, name, target, plain_access, only } => {
            // In the fake, `api` of `laptop` is the one service that was added from elsewhere.
            let from_elsewhere = name == "api" && tunnel.ends_with("laptop");
            let known = ["web", "db", "files", "ssh"].contains(&name.as_str()) || (from_elsewhere && only.as_deref() == Some("change"));
            match only.as_deref() {
                Some("new") if known => {
                    eprintln!("error: `{tunnel}` has a service `{name}` already. `zae-tunnel service set {tunnel} {name} …` changes it");
                    std::process::exit(1)
                }
                Some("new") if target.is_none() => {
                    eprintln!("error: say where the service leads, as in `service add {tunnel} {name} 8080`");
                    std::process::exit(2)
                }
                Some("change") if !known => {
                    eprintln!("error: `{tunnel}` has no service `{name}`. `zae-tunnel service add {tunnel} {name} TARGET` adds it");
                    std::process::exit(1)
                }
                Some("change") if target.is_none() && plain_access.is_none() => {
                    eprintln!("error: say what to change: a TARGET, or --plain-access on|off");
                    std::process::exit(2)
                }
                _ => {}
            }
            let adding = if only.is_some() { "" } else { " adding it if new" };
            match here(&tunnel) {
            Err(()) => std::process::exit(1),
            Ok(Some(full)) => {
                println!("[{full} is registered on this machine: changing it here, with no broker]");
                match target {
                    Some(t) => println!("would: expose `{name}` of `{full}`, leading to {t}{}{adding}", plain(plain_access)),
                    None => println!("would: change service `{name}` of `{full}`{}", plain(plain_access).trim_end_matches(',')),
                }
            }
            Ok(None) => {
                if plain_access.is_some() {
                    eprintln!("error: plain access is changed on the tunnel's box alone, and `{tunnel}` is not registered on this machine");
                    std::process::exit(1);
                }
                let Some(target) = target else {
                    eprintln!("error: say where the service leads, as in `expose {tunnel} {name} 8080`");
                    std::process::exit(2)
                };
                let (b, t) = qualified(&tunnel);
                if only.as_deref() == Some("change") {
                    if !from_elsewhere {
                        set_on_box(&tunnel, &name);
                    }
                    println!("[{tunnel} is not registered on this machine: asking its broker]");
                    println!("would: ask the broker to lead service `{name}` of `{t}` to {target} instead");
                    println!("       `{name}` was added from elsewhere, so it may be changed from elsewhere");
                    println!("       its box takes it only if someone there allowed {target}:  {} {tunnel} {target}", says("allow"));
                    let _ = b;
                    return;
                }
                println!("[{tunnel} is not registered on this machine: asking its broker]");
                new_service_remote(&at(b), &t, &name, &target)
            }
        }
        }
        C::Unexpose { tunnel, name } => match here(&tunnel) {
            Err(()) => std::process::exit(1),
            Ok(Some(full)) => {
                println!("[{full} is registered on this machine: changing it here, with no broker]");
                println!("would: remove service `{name}` from `{full}`");
            }
            Ok(None) => {
                if shape_g() && !(name == "api" && tunnel.ends_with("laptop")) {
                    set_on_box(&tunnel, &name);
                }
                let (b, t) = qualified(&tunnel);
                println!("[{tunnel} is not registered on this machine: asking its broker]");
                remove_service_remote(&at(b), &t, &name)
            }
        },
        C::Allow { tunnel, target } => match here(&tunnel) {
            Err(()) => std::process::exit(1),
            Ok(Some(full)) => println!("would: let the owner of `{full}` expose {target} from elsewhere"),
            Ok(None) => not_here(&tunnel),
        },
        C::Disallow { tunnel, target } => match here(&tunnel) {
            Err(()) => std::process::exit(1),
            Ok(Some(full)) => println!("would: let the owner of `{full}` expose {target} from elsewhere no more"),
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

fn set_on_box(tunnel: &str, name: &str) -> ! {
    eprintln!("error: service `{name}` of `{tunnel}` was set on the tunnel's box, and only its box changes or removes it");
    eprintln!("       from elsewhere you change or remove only a service that was added from elsewhere");
    std::process::exit(1)
}

fn find_broker(given: Option<&str>) -> &'static str {
    match given {
        Some(g) if g.contains("k3j2x9a1bc") => "k3j2x9a1bc.execute-api.us-east-1.amazonaws.com",
        Some(g) if g.contains("tunnel.dev.zeroae.com") => "tunnel.dev.zeroae.com",
        Some(g) => {
            eprintln!("error: nobody is signed in to `{g}` on this machine");
            std::process::exit(1)
        }
        None => "tunnel.dev.zeroae.com",
    }
}

fn not_here(tunnel: &str) {
    eprintln!("error: `{tunnel}` is not registered on this machine. Only someone at a tunnel's box says what may be exposed from elsewhere");
    std::process::exit(1)
}
