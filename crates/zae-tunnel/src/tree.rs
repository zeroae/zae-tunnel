//! Every command that the repository names is one that the program has (#159).
//!
//! A reader copies a command from a page, a script, an example or a message of the tree,
//! and it should run. The test reads every tracked file, finds each place that spells a
//! command as `zae-tunnel …`, and checks it against the program's own commands: each word
//! that picks a command, and each option. Prose that only says "zae-tunnel" and goes on in
//! words is no command, unless its next word is one of the program's commands, or one it
//! had before ADR 0006 removed it with no alias. Where it is code (at the start of a span
//! in backticks, after `$ `, or after a variable set for it), any word that is no command
//! is wrong.

use std::{fs, path::Path, process::Command};

use clap::CommandFactory;

use super::Arguments;

/// The commands that ADR 0006 removed, as `main` at `d5870c6` spelled them, with no alias.
const REMOVED: [&str; 12] = [
    "register",
    "unregister",
    "registration-code",
    "run",
    "remove",
    "tunnels",
    "mapping",
    "sign-in",
    "sign-out",
    "status",
    "service install",
    "service uninstall",
];

/// What keeps the commands of its day: dated research notes, and the ADRs, which change
/// only by a new ADR that supersedes them (`docs/agents/domain.md`). And this file, whose
/// tests spell what is wrong.
const OF_THEIR_DAY: [&str; 3] = [
    "docs/research/",
    "docs/adr/",
    "crates/zae-tunnel/src/tree.rs",
];

/// Where the tree spells a removed command on purpose, and why.
const KEPT: [(&str, &str); 4] = [
    // The mark of an installation of the old name, which `agent install` replaces.
    (
        "crates/zae-tunnel/src/agent/launchd.rs",
        "zae-tunnel service install",
    ),
    (
        "crates/zae-tunnel/src/agent/systemd.rs",
        "zae-tunnel service install",
    ),
    // The key that a page keeps its sign-in under, in the browser's storage.
    ("packages/zae-tunnel/src/sign-in.ts", "zae-tunnel sign-in"),
    (
        "packages/zae-tunnel/test/sign-in.test.mjs",
        "zae-tunnel sign-in",
    ),
];

/// The commands that the program has on Windows alone, hidden: what its Run key starts.
const ON_WINDOWS: [&str; 2] = ["agent start", "agent agent"];

const PROGRAM: &str = "zae-tunnel";

/// Each command that the line spells and the program does not have: what was spelled,
/// and why it is none.
fn misnamed(line: &str, program: &clap::Command) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for (at, _) in line.match_indices(PROGRAM) {
        let before = &line[..at];
        let after = &line[at + PROGRAM.len()..];
        let joined = before
            .chars()
            .next_back()
            .is_some_and(|it| it.is_alphanumeric() || "_-/@.".contains(it));
        // The value of another program's option, as the package of `cargo test -p`.
        let valued = before
            .split_whitespace()
            .next_back()
            .is_some_and(|it| it.starts_with('-'));
        if joined || valued || !after.starts_with(' ') {
            continue;
        }
        found.extend(spelled(after, code(before), program));
    }
    found
}

/// Whether what follows is code: it starts a span in backticks, follows a prompt, or
/// follows a variable set for the command.
fn code(before: &str) -> bool {
    if before.ends_with('`') || before.ends_with("$ ") {
        return true;
    }
    before.ends_with(' ')
        && before.split_whitespace().next_back().is_some_and(|last| {
            last.split_once('=').is_some_and(|(name, _)| {
                name.starts_with(|it: char| it.is_ascii_uppercase())
                    && name
                        .chars()
                        .all(|it| it.is_ascii_uppercase() || it.is_ascii_digit() || it == '_')
            })
        })
}

/// The command spelled after the program's name, up to where the command ends.
fn spelled(after: &str, code: bool, program: &clap::Command) -> Vec<(String, String)> {
    let end = after
        .find(['`', '#', ';', '|', '&', ')', '\\', '<', '>'])
        .unwrap_or(after.len());
    let mut found = Vec::new();
    let mut command = program;
    let mut path = vec![PROGRAM.to_owned()];
    let mut picking = true;
    for token in after[..end].split_whitespace() {
        let word = token.trim_end_matches(['"', '\'', ',', '.', ':', ']', '\r']);
        let shown = || path.join(" ");
        if let Some(option) = word.strip_prefix("--") {
            let option = option.split('=').next().unwrap_or_default();
            // `--` alone ends the options, and `-->` ends a comment.
            let named = option.starts_with(|it: char| it.is_ascii_lowercase());
            let known = !named
                || option == "help"
                || (path.len() == 1 && option == "version")
                || command
                    .get_arguments()
                    .any(|it| it.get_long() == Some(option));
            if !known {
                found.push((
                    format!("{} --{option}", shown()),
                    format!("`{}` has no option --{option}", shown()),
                ));
            }
            continue;
        }
        if !picking || word.starts_with('-') {
            continue;
        }
        if !command.has_subcommands() {
            picking = false;
            continue;
        }
        let is_word = word.starts_with(|it: char| it.is_ascii_lowercase())
            && word.chars().all(|it| it.is_ascii_lowercase() || it == '-');
        if !is_word {
            break;
        }
        if let Some(it) = command.find_subcommand(word) {
            command = it;
            path.push(word.to_owned());
            continue;
        }
        let tried = format!("{} {word}", path[1..].join(" "))
            .trim_start()
            .to_owned();
        if ON_WINDOWS.contains(&tried.as_str()) {
            break;
        }
        if REMOVED.contains(&tried.as_str()) {
            found.push((
                format!("{PROGRAM} {tried}"),
                "ADR 0006 removed it, with no alias".into(),
            ));
        } else if code {
            found.push((
                format!("{PROGRAM} {tried}"),
                format!("`{}` has no command {word}", shown()),
            ));
        }
        break;
    }
    found
}

/// Every tracked file of the repository, by its path from the root.
fn tracked(root: &Path) -> Vec<String> {
    let listed = Command::new("git")
        .args(["-c", "core.quotePath=false", "ls-files", "-z"])
        .current_dir(root)
        .output()
        .expect("git lists the tracked files");
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    String::from_utf8(listed.stdout)
        .expect("the paths are UTF-8")
        .split('\0')
        .filter(|it| !it.is_empty())
        .map(str::to_owned)
        .collect()
}

#[test]
fn every_command_the_tree_names_is_one_the_program_has() {
    let program = Arguments::command();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut wrong = Vec::new();
    for path in tracked(&root) {
        if OF_THEIR_DAY.iter().any(|it| path.starts_with(it)) {
            continue;
        }
        // A file that is not text names no command; one deleted and not yet staged is gone.
        let Ok(text) = fs::read_to_string(root.join(&path)) else {
            continue;
        };
        for (number, line) in text.lines().enumerate() {
            for (spelled, why) in misnamed(line, &program) {
                let kept = KEPT
                    .iter()
                    .any(|(file, it)| *file == path && spelled.starts_with(it));
                if !kept {
                    wrong.push(format!("{path}:{}: `{spelled}`: {why}", number + 1));
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "these name a command that the program does not have:\n{}",
        wrong.join("\n")
    );
}

#[test]
fn a_removed_command_is_found_in_prose_code_and_messages() {
    let program = Arguments::command();
    let wrong = |line| {
        misnamed(line, &program)
            .into_iter()
            .map(|(it, _)| it)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        wrong("On the device, run `zae-tunnel register` and paste the code."),
        ["zae-tunnel register"]
    );
    assert_eq!(
        wrong("\"not signed in\\nTo sign in: zae-tunnel sign-in https://x\""),
        ["zae-tunnel sign-in"]
    );
    assert_eq!(
        wrong("ZAE_TUNNEL_CONFIG_DIR=$device zae-tunnel mapping add home web 8080"),
        ["zae-tunnel mapping"]
    );
    assert_eq!(
        wrong("Made by `zae-tunnel service install`"),
        ["zae-tunnel service install"]
    );
    assert_eq!(
        wrong("the zae-tunnel service uninstall command"),
        ["zae-tunnel service uninstall"]
    );
}

#[test]
fn in_code_any_word_that_is_no_command_is_found_and_so_is_an_option_no_command_has() {
    let program = Arguments::command();
    let wrong = |line| {
        misnamed(line, &program)
            .into_iter()
            .map(|(it, _)| it)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        wrong("`zae-tunnel frobnicate desk`"),
        ["zae-tunnel frobnicate"]
    );
    assert_eq!(
        wrong("$ zae-tunnel agent start-now"),
        ["zae-tunnel agent start-now"]
    );
    assert_eq!(
        wrong("`zae-tunnel connect desk web --broker https://x`"),
        ["zae-tunnel connect --broker"]
    );
    assert_eq!(
        wrong("zae-tunnel list \"$URL\" --tunnels"),
        ["zae-tunnel list --tunnels"]
    );
}

#[test]
fn a_command_the_program_has_and_prose_that_names_none_pass() {
    let program = Arguments::command();
    let lines = [
        "zae-tunnel reaches a local port on a device through AWS Systems Manager sessions.",
        "the zae-tunnel agent runs the tunnels of this machine",
        "pnpm --filter @zeroae/zae-tunnel build",
        "a zae-tunnel-agent run, and zae-tunnel's own",
        "ZAE_TUNNEL_CONFIG_DIR=$device zae-tunnel agent set --rate-cap 1000000       # it prints",
        "sleep 10; ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel list \"$URL\" --json    # home, web",
        "\"To sign in: zae-tunnel auth \\",
        "`zae-tunnel connect \"$URL/home\" http:8080 --save --rate-cap 1 --address 127.0.0.1`",
        "`zae-tunnel --version`, `zae-tunnel service set --help`",
        "its console window starts `zae-tunnel agent agent` without one",
        "cargo test -p zae-tunnel --test installed --locked -- --ignored",
        "<!-- Made by `zae-tunnel agent install`. To undo it: zae-tunnel agent uninstall -->",
    ];
    for line in lines {
        assert_eq!(misnamed(line, &program), [], "{line}");
    }
}
