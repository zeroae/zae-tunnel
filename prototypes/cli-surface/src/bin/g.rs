//! PROTOTYPE. Shape G: the tunnel's own commands at the top, since the program is named
//! for the tunnel, and everything else under a group: `service`, `auth`, `agent`.
use clap::{Arg, ArgAction, Command};
use cli_surface_prototype::flat;

/// (group, what it is for, [(the name here, the name in shape D)])
const GROUPS: &[(&str, &str, &[(&str, &str)])] = &[
    (
        "service",
        "What a tunnel leads to on its box: add, set, remove, allow, disallow",
        &[("add", "expose"), ("set", "expose"), ("remove", "unexpose"), ("allow", "allow"), ("disallow", "disallow")],
    ),
    (
        "auth",
        "Sign in to brokers and out of them, and choose the default: login, logout, whoami, switch",
        &[("login", "login"), ("logout", "logout"), ("whoami", "whoami"), ("switch", "switch")],
    ),
    (
        "agent",
        "The agent of this machine, which runs its saved listeners and its tunnels: run, install, uninstall, status, set",
        &[("run", "run"), ("install", "install"), ("uninstall", "uninstall"), ("status", "status"), ("set", "set")],
    ),
];

const HELP: &str = "{about}

{usage-heading} {usage}

\x1b[1;4mTunnels:\x1b[0m
  \x1b[1mlist\x1b[0m        List your tunnels at every broker, and those registered on this machine
  \x1b[1mshow\x1b[0m        Show one tunnel in full: its services, their targets and what listens here
  \x1b[1mcreate\x1b[0m      Make a tunnel, and register it on a box with a one-use code
  \x1b[1mdelete\x1b[0m      Remove a tunnel
  \x1b[1mconnect\x1b[0m     Open ports of this machine that lead to a tunnel's services
  \x1b[1mdisconnect\x1b[0m  Forget a saved listener, and close its port

\x1b[1;4mCommand groups:\x1b[0m
  \x1b[1mservice\x1b[0m     What a tunnel leads to on its box: add, set, remove, allow, disallow
  \x1b[1mauth\x1b[0m        Sign in to brokers and out of them, and choose the default: login, logout, whoami, switch
  \x1b[1magent\x1b[0m       The agent of this machine, which runs its saved listeners and its tunnels: run, install, uninstall, status, set

\x1b[1;4mOptions:\x1b[0m
{options}

{after-help}";

fn main() {
    let flat = flat::command();
    let mut cli = Command::new("zae-tunnel")
        .bin_name("zae-tunnel")
        .about("Reaches a local port on a box through a tunnel in your own AWS account")
        .help_template(HELP)
        .after_help(flat::AFTER.replace("`switch`", "`auth switch`"))
        .subcommand_required(true)
        .arg_required_else_help(true)
        .arg(Arg::new("json").long("json").global(true).action(ArgAction::SetTrue).help("Print what a command finds as JSON"))
        .arg(Arg::new("verbose").short('v').long("verbose").global(true).action(ArgAction::SetTrue).help("Say more of what is done"));
    let grouped = |name: &str| GROUPS.iter().any(|g| g.2.iter().any(|c| c.1 == name));
    for c in flat.get_subcommands().filter(|c| !grouped(c.get_name())) {
        cli = cli.subcommand(c.clone());
    }
    for (group, about, commands) in GROUPS {
        let mut g = Command::new(*group).about(*about).subcommand_required(true).arg_required_else_help(true);
        for (here, there) in *commands {
            let c = flat.get_subcommands().find(|c| c.get_name() == *there).unwrap().clone();
            let c = match (*group, *here) {
                ("service", "add") => c.about("Add a service to a tunnel: at once on the tunnel's box, through the broker from elsewhere"),
                ("service", "set") => c.about("Change a service's target, or its plain access"),
                _ => c,
            };
            g = g.subcommand(c.name(*here));
        }
        cli = cli.subcommand(g);
    }
    // Parses for the help and the errors of this shape, and then does what shape D does.
    let _ = cli.get_matches();
    let mut args: Vec<String> = std::env::args().collect();
    if let Some(at) = args.iter().skip(1).position(|a| !a.starts_with('-')).map(|at| at + 1)
        && let Some(group) = GROUPS.iter().find(|g| g.0 == args[at])
    {
        args.remove(at);
        if let Some(verb) = args.iter_mut().skip(at).find(|a| group.2.iter().any(|c| c.0 == *a)) {
            let only = match (group.0, verb.as_str()) {
                ("service", "add") => Some("new"),
                ("service", "set") => Some("change"),
                _ => None,
            };
            *verb = group.2.iter().find(|c| c.0 == verb).unwrap().1.to_string();
            if let Some(only) = only {
                args.push(format!("--only={only}"));
            }
        }
    }
    cli_surface_prototype::SHAPE_G.store(true, std::sync::atomic::Ordering::Relaxed);
    flat::run(args)
}
