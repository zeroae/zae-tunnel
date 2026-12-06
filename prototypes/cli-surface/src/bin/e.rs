//! PROTOTYPE. Shape E: shape D's commands, each doing what it does there, under four
//! command groups. `expose` and `unexpose` are `service add` and `service remove` here.
use clap::{Arg, ArgAction, Command};
use cli_surface_prototype::flat;

/// (group, what it is for, [(the name here, the name in shape D)])
const GROUPS: &[(&str, &str, &[(&str, &str)])] = &[
    (
        "tunnel",
        "Your tunnels, and those registered on this machine: list, make, remove and connect to them",
        &[("list", "list"), ("show", "show"), ("create", "create"), ("delete", "delete"), ("connect", "connect"), ("disconnect", "disconnect")],
    ),
    (
        "service",
        "What a tunnel leads to on its box: each service is a name for one address there",
        &[("add", "expose"), ("remove", "unexpose"), ("allow", "allow"), ("disallow", "disallow")],
    ),
    (
        "auth",
        "Sign in to brokers and out of them, and choose the default",
        &[("login", "login"), ("logout", "logout"), ("whoami", "whoami"), ("switch", "switch")],
    ),
    (
        "agent",
        "The agent of this machine, which runs its saved listeners and the tunnels registered on it",
        &[("run", "run"), ("install", "install"), ("uninstall", "uninstall")],
    ),
];

fn main() {
    let flat = flat::command();
    let mut cli = Command::new("zae-tunnel")
        .bin_name("zae-tunnel")
        .about("Reaches a local port on a box through a tunnel in your own AWS account")
        .after_help(flat::AFTER.replace("`switch`", "`auth switch`"))
        .subcommand_required(true)
        .arg_required_else_help(true)
        .arg(Arg::new("json").long("json").global(true).action(ArgAction::SetTrue).help("Print what a command finds as JSON"))
        .arg(Arg::new("verbose").short('v').long("verbose").global(true).action(ArgAction::SetTrue).help("Say more of what is done"));
    for (group, about, commands) in GROUPS {
        let mut g = Command::new(*group).about(*about).subcommand_required(true).arg_required_else_help(true);
        for (here, there) in *commands {
            let c = flat.get_subcommands().find(|c| c.get_name() == *there).unwrap().clone();
            g = g.subcommand(c.name(*here));
        }
        cli = cli.subcommand(g);
    }
    // Parses for the help and the errors of this shape, and then does what shape D does.
    let _ = cli.get_matches();
    let mut args: Vec<String> = std::env::args().collect();
    let at = args.iter().position(|a| GROUPS.iter().any(|g| g.0 == a)).unwrap();
    let group = GROUPS.iter().find(|g| g.0 == args[at]).unwrap();
    args.remove(at);
    if let Some(verb) = args.iter_mut().skip(at).find(|a| group.2.iter().any(|c| c.0 == *a)) {
        *verb = group.2.iter().find(|c| c.0 == verb).unwrap().1.to_string();
    }
    flat::run(args)
}
