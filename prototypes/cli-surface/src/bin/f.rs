//! PROTOTYPE. Shape F: shape D, with the agent's three commands under `agent`.
use clap::{Arg, ArgAction, Command};
use cli_surface_prototype::flat;

const AGENT: &[&str] = &["run", "install", "uninstall"];

fn main() {
    let flat = flat::command();
    let at = flat::HELP.find("\x1b[1;4mThe agent of this machine").unwrap();
    let options = flat::HELP.find("\x1b[1;4mOptions").unwrap();
    let help = format!(
        "{}\x1b[1;4mCommand groups:\x1b[0m\n  \x1b[1magent\x1b[0m       The agent of this machine, which runs its saved listeners and the tunnels registered on it: run, install, uninstall\n\n{}",
        &flat::HELP[..at],
        &flat::HELP[options..]
    );
    let mut agent = Command::new("agent")
        .about("The agent of this machine, which runs its saved listeners and the tunnels registered on it")
        .subcommand_required(true)
        .arg_required_else_help(true);
    let mut cli = Command::new("zae-tunnel")
        .bin_name("zae-tunnel")
        .about("Reaches a local port on a box through a tunnel in your own AWS account")
        .help_template(help)
        .after_help(flat::AFTER)
        .subcommand_required(true)
        .arg_required_else_help(true)
        .arg(Arg::new("json").long("json").global(true).action(ArgAction::SetTrue).help("Print what a command finds as JSON"))
        .arg(Arg::new("verbose").short('v').long("verbose").global(true).action(ArgAction::SetTrue).help("Say more of what is done"));
    for c in flat.get_subcommands() {
        if AGENT.contains(&c.get_name()) {
            agent = agent.subcommand(c.clone());
        } else {
            cli = cli.subcommand(c.clone());
        }
    }
    // Parses for the help and the errors of this shape, and then does what shape D does.
    let _ = cli.subcommand(agent).get_matches();
    let mut args: Vec<String> = std::env::args().collect();
    if let Some(at) = args.iter().position(|a| a == "agent") {
        args.remove(at);
    }
    flat::run(args)
}
