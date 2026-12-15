//! The handbook's command reference, `docs/reference/cli.md`, is the program's help
//! rendered (ADR-0001-008, decision 3; #190, decision 15).
//!
//! The test renders the page from the program's commands and fails when the committed page
//! differs, so a change to a command's help changes the page in the same pull request.
//! `WRITE_REFERENCE=1` writes the page in place of comparing it.

use std::{env, fs, path::Path};

use clap::CommandFactory;

use super::{
    Arguments, HELP,
    tests::{shown, strip},
};

/// Where the page is, from the crate's folder.
const PAGE: &str = "../../docs/reference/cli.md";

/// The switch that writes the page.
const WRITE: &str = "WRITE_REFERENCE";

/// What the page says before the commands.
const INTRO: &str = "\
# Reference: commands

<!-- A test renders this page from the program's commands: crates/zae-tunnel/src/reference.rs. -->

Every command of `zae-tunnel` and each of its options, in the words of the program's own \
help, in the order of its top help. Each command takes `--help` too, which prints what its \
part of this page says. This page is rendered from the program's commands, so a change to \
it is a change to their help: [Develop and release](../develop.md#the-command-reference) \
says how to write it again.
";

/// The page, as the program's commands render it: the parts of the top help, each
/// command with its usage, its help and its options, and then what the top help ends
/// with.
fn render(mut program: clap::Command, top_help: &str) -> String {
    program.build();
    let mut page = vec![INTRO.trim_end().to_owned()];
    page.extend(about(&program));
    page.push(usage(&program));
    for (heading, listed) in parts(top_help) {
        page.push(format!("## {heading}"));
        if heading == "Options" {
            page.extend(options(&program));
            continue;
        }
        for name in listed {
            let command = shown(&program).find(|it| it.get_name() == name);
            let command = command.unwrap_or_else(|| panic!("the top help lists {name}"));
            page.extend(rendered(command, top_help, "###"));
        }
    }
    page.extend(after(&program));
    page.join("\n\n") + "\n"
}

/// The parts of the top help, each with the names of the commands that it lists.
fn parts(top_help: &str) -> Vec<(String, Vec<String>)> {
    let mut parts: Vec<(String, Vec<String>)> = Vec::new();
    for line in strip(top_help).lines() {
        if let Some(heading) = line.strip_suffix(':').filter(|it| !it.starts_with(' ')) {
            parts.push((heading.to_owned(), Vec::new()));
        } else if let (Some(listed), Some((_, it))) = (line.strip_prefix("  "), parts.last_mut()) {
            it.extend(listed.split_whitespace().next().map(str::to_owned));
        }
    }
    parts
}

/// A command, and the commands of a group after it, in the order that the top help
/// lists them in.
fn rendered(command: &clap::Command, top_help: &str, level: &str) -> Vec<String> {
    let mut found = vec![format!("{level} `{}`", spelled(command))];
    found.extend(about(command));
    found.push(usage(command));
    found.extend(arguments(command));
    let listed = listed_in_group(command.get_name(), top_help);
    let mut commands: Vec<_> = shown(command).collect();
    let at = |it: &clap::Command| listed.iter().position(|name| name == it.get_name());
    commands.sort_by_key(|it| at(it).unwrap_or(usize::MAX));
    for it in commands {
        found.extend(rendered(it, top_help, &format!("{level}#")));
    }
    found
}

/// The commands that the top help's line for a group ends with.
fn listed_in_group(group: &str, top_help: &str) -> Vec<String> {
    let line = strip(top_help);
    let line = line
        .lines()
        .find(|it| it.split_whitespace().next() == Some(group));
    let listed = line.and_then(|it| it.rsplit_once(": ")).map(|(_, it)| it);
    listed.map_or_else(Vec::new, |it| it.split(", ").map(str::to_owned).collect())
}

/// The command as a person types it.
fn spelled(command: &clap::Command) -> String {
    let name = command.get_bin_name().unwrap_or(command.get_name());
    name.to_owned()
}

/// What `--help` says of the command, a paragraph each.
fn about(command: &clap::Command) -> Vec<String> {
    let about = command.get_long_about().or(command.get_about());
    let about = about.map(ToString::to_string).unwrap_or_default();
    about
        .split("\n\n")
        .map(str::to_owned)
        .filter(|it| !it.is_empty())
        .collect()
}

fn usage(command: &clap::Command) -> String {
    let usage = command.clone().render_usage().to_string();
    format!("```text\n{usage}\n```")
}

/// The arguments and options of a command, apart from `--help`, which every command
/// takes.
fn arguments(command: &clap::Command) -> Vec<String> {
    let shown = || command.get_arguments().filter(|it| !it.is_hide_set());
    let positional: Vec<_> = shown().filter(|it| it.is_positional()).collect();
    let options: Vec<_> = shown()
        .filter(|it| !it.is_positional() && it.get_id() != "help")
        .collect();
    let mut found = Vec::new();
    for (heading, arguments) in [("Arguments:", positional), ("Options:", options)] {
        if !arguments.is_empty() {
            found.push(heading.to_owned());
            found.push(listed(&arguments));
        }
    }
    found
}

/// The top help's options.
fn options(program: &clap::Command) -> Vec<String> {
    let options: Vec<_> = program
        .get_arguments()
        .filter(|it| !it.is_hide_set())
        .collect();
    vec![listed(&options)]
}

/// Arguments as a list, each with what its help says, and its default and the values it
/// takes as `--help` gives them.
fn listed(arguments: &[&clap::Arg]) -> String {
    let item = |it: &&clap::Arg| {
        let help = it.get_long_help().or(it.get_help());
        let mut help = help.map(ToString::to_string).unwrap_or_default();
        let takes_values = it.get_action().takes_values();
        let values: Vec<_> = it
            .get_possible_values()
            .into_iter()
            .filter(|it| !it.is_hide_set())
            .collect();
        if takes_values && !values.is_empty() && !it.is_hide_possible_values_set() {
            let values: Vec<_> = values.iter().map(|it| it.get_name()).collect();
            help = format!("{help} [possible values: {}]", values.join(", "));
        }
        let defaults: Vec<_> = it
            .get_default_values()
            .iter()
            .map(|it| it.to_string_lossy())
            .collect();
        if takes_values && !defaults.is_empty() && !it.is_hide_default_value_set() {
            help = format!("{help} [default: {}]", defaults.join(", "));
        }
        let spelled = match (it.get_short(), it.get_long()) {
            (Some(short), Some(_)) => format!("-{short}, {it}"),
            _ => it.to_string(),
        };
        format!("- `{spelled}`: {help}")
    };
    let items: Vec<_> = arguments.iter().map(item).collect();
    items.join("\n")
}

/// What the top help ends with: how a tunnel and a broker are named, and the environment.
fn after(program: &clap::Command) -> Vec<String> {
    let after = program
        .get_after_help()
        .map(ToString::to_string)
        .unwrap_or_default();
    let mut found = vec!["## Names".to_owned()];
    for part in after.split("\n\n") {
        let mut lines = part.lines();
        match lines.clone().next() {
            Some(heading) if heading.ends_with(':') && !heading.starts_with(' ') => {
                lines.next();
                found.push(format!("## {}", heading.trim_end_matches(':')));
                found.push(definitions(lines));
            }
            _ => found.push(lines.collect::<Vec<_>>().join(" ")),
        }
    }
    found
}

/// A list of names, each with what it is, from lines as `  NAME  What it is`, where a
/// line indented further goes on with the one before.
fn definitions<'a>(lines: impl Iterator<Item = &'a str>) -> String {
    let mut items: Vec<String> = Vec::new();
    for line in lines {
        match (line.strip_prefix("   "), items.last_mut()) {
            (Some(more), Some(item)) => {
                item.push(' ');
                item.push_str(more.trim());
            }
            _ => {
                let (name, what) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
                items.push(format!("- `{name}`: {}", what.trim()));
            }
        }
    }
    items.join("\n")
}

#[test]
fn the_command_reference_is_the_one_the_commands_render() {
    let page = Path::new(env!("CARGO_MANIFEST_DIR")).join(PAGE);
    let rendered = render(Arguments::command(), HELP);
    if env::var_os(WRITE).is_some_and(|it| it == "1") {
        fs::write(&page, &rendered).expect("the page is written");
        return;
    }
    let again = format!("To write it: {WRITE}=1 cargo test -p zae-tunnel reference");
    let committed = fs::read_to_string(&page)
        .unwrap_or_else(|error| panic!("docs/reference/cli.md: {error}. {again}"));
    let differs = committed
        .lines()
        .zip(rendered.lines())
        .position(|(a, b)| a != b);
    let line = differs.unwrap_or(committed.lines().count().min(rendered.lines().count()));
    assert!(
        committed == rendered,
        "docs/reference/cli.md is not what the program's commands render, from line {}:\n\
         committed: {:?}\nrendered:  {:?}\n{again}",
        line + 1,
        committed.lines().nth(line).unwrap_or_default(),
        rendered.lines().nth(line).unwrap_or_default(),
    );
}

#[test]
fn a_hidden_command_and_a_hidden_option_are_left_out() {
    // As the agent's commands that Windows alone has, which are hidden: by a name no
    // platform's agent has, since a second `start` beside Windows' own fails to build.
    let with = |hidden: bool| {
        let start = clap::Command::new("stand-in").about("Start the agent that is installed");
        let now = clap::Arg::new("now").long("now").help("At once");
        let program = Arguments::command().mut_subcommand("agent", |agent| {
            agent
                .subcommand(start.hide(hidden))
                .mut_subcommand("set", |set| set.arg(now.hide(hidden)))
        });
        render(program, HELP)
    };
    let (hidden, shown) = (with(true), with(false));
    assert!(
        shown.contains("agent stand-in`") && shown.contains("--now"),
        "{shown}"
    );
    assert!(!hidden.contains("agent stand-in"), "{hidden}");
    assert!(!hidden.contains("--now"), "{hidden}");
}
