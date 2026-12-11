//! Every command that the repository names is one that the program has (#159).
//!
//! A reader copies a command from a page, a script, an example or a message of the tree,
//! and it should run. The test reads every tracked file, finds each place that spells a
//! command as `zae-tunnel …`, and checks it against the program's own commands: each word
//! that picks a command, and each option. Prose that only says "zae-tunnel" and goes on in
//! words is no command, unless its next word is one of the program's commands, or one it
//! had before ADR 0006 removed it with no alias. Where it is code (at the start of a span
//! in backticks, after `$ `, after a variable set for it, at the start of a script's line
//! or after a workflow's `run:`), any word that is no command is wrong. A line that ends
//! in `\`, or in a span in backticks that the name opened, goes on in the next.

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

/// The lines that spell a removed command on purpose: a file, and what its line holds.
const KEPT: [(&str, &str); 7] = [
    // The mark of an installation of the old name, which `agent install` replaces.
    (
        "crates/zae-tunnel/src/agent/launchd.rs",
        "\"Made by `zae-tunnel service install`\"",
    ),
    (
        "crates/zae-tunnel/src/agent/systemd.rs",
        "\"Made by `zae-tunnel service install`\"",
    ),
    // The key that a page keeps its sign-in under, in the browser's storage.
    (
        "packages/zae-tunnel/src/sign-in.ts",
        "`zae-tunnel sign-in ${this.broker}`",
    ),
    (
        "packages/zae-tunnel/test/sign-in.test.mjs",
        "`zae-tunnel sign-in ${signIn.broker}`",
    ),
    // PROTOTYPE (issue #352): the same key, in the tests of the new document.
    (
        "packages/zae-tunnel/test/issuer.test.mjs",
        "`zae-tunnel sign-in ${signIn.broker}`",
    ),
    (
        "packages/zae-tunnel/test/issuer.test.mjs",
        "`zae-tunnel sign-in ${deployment.url}`",
    ),
    (
        "packages/zae-tunnel/test/issuer.test.mjs",
        "`zae-tunnel sign-in ${broker}`",
    ),
];

/// The commands that the program has on Windows alone, hidden: what its Run key starts.
const ON_WINDOWS: [&str; 2] = ["agent start", "agent agent"];

/// The options of other programs whose value is a package named so, as `cargo test -p`.
const PACKAGE_OPTIONS: [&str; 4] = ["-p", "--package", "--filter", "--bin"];

/// How a path that runs the program starts.
const RUN_FROM: [&str; 5] = ["/", ".", "~", "$", "target/"];

/// The files whose every line is a command, as a shell runs it.
const SCRIPTS: [&str; 3] = [".sh", ".bash", ".ps1"];

/// How many lines one line may go on in.
const LONGEST: usize = 4;

const PROGRAM: &str = "zae-tunnel";

/// A command that the tree spells, and why the program has no such command.
#[derive(Debug, PartialEq)]
struct Wrong {
    spelled: String,
    why: String,
}

/// Each command that a file spells and the program does not have, with the number of the
/// line it starts on.
fn wrong_in(path: &str, text: &str, program: &clap::Command) -> Vec<(usize, Wrong)> {
    let script = SCRIPTS.iter().any(|it| path.ends_with(it));
    let mut found = Vec::new();
    for (number, line) in read_lines(text) {
        let kept = KEPT
            .iter()
            .any(|(file, it)| *file == path && line.contains(it));
        if !kept {
            found.extend(misnamed(&line, script, program).map(|it| (number, it)));
        }
    }
    found
}

/// The lines of a text as a reader reads them, each with its number: a line that ends in
/// `\`, or in a span in backticks that holds the program's name, goes on in the next,
/// after its indentation and its comment's mark.
fn read_lines(text: &str) -> Vec<(usize, String)> {
    let mut lines = Vec::new();
    let mut current: Option<(usize, String, usize)> = None;
    for (number, line) in text.lines().enumerate() {
        let (start, mut read, joined) = match current.take() {
            Some((start, read, joined)) => (start, read + without_mark(line), joined + 1),
            None => (number + 1, line.to_owned(), 0),
        };
        let continued = read.trim_end().ends_with('\\') && read.contains(PROGRAM);
        if joined < LONGEST && continued {
            read.truncate(read.trim_end().len() - 1);
            current = Some((start, read, joined));
        } else if joined < LONGEST && open_span_named(&read) {
            read.push(' ');
            current = Some((start, read, joined));
        } else {
            lines.push((start, read));
        }
    }
    lines.extend(current.map(|(start, read, _)| (start, read)));
    lines
}

/// The line with no indentation and no mark of a comment.
fn without_mark(line: &str) -> &str {
    let line = line.trim_start();
    let line = ["//!", "///", "//", "#", "*"]
        .iter()
        .find_map(|mark| line.strip_prefix(mark))
        .unwrap_or(line);
    line.trim_start()
}

/// Whether the line ends in a span in backticks that the program's name is in.
fn open_span_named(line: &str) -> bool {
    line.matches('`').count() % 2 == 1
        && line
            .rsplit_once('`')
            .is_some_and(|(_, open)| open.contains(PROGRAM))
}

/// Each command that the line spells and the program does not have.
fn misnamed<'a>(
    line: &'a str,
    script: bool,
    program: &'a clap::Command,
) -> impl Iterator<Item = Wrong> + 'a {
    line.match_indices(PROGRAM).flat_map(move |(at, _)| {
        let before = &line[..at];
        let after = &line[at + PROGRAM.len()..];
        // A path that the program is run by, as `target/release/zae-tunnel`: what comes
        // before it decides. Any other, as `zeroae/zae-tunnel`, names something else.
        let path_start = before
            .rfind(|it: char| it.is_whitespace() || it == '`')
            .map_or(0, |it| it + 1);
        let path = &before[path_start..];
        let joined = match before.chars().next_back() {
            Some('/') => !RUN_FROM.iter().any(|it| path.starts_with(it)),
            Some(it) => it.is_alphanumeric() || "_-.@".contains(it),
            None => false,
        };
        // A package's name, as `cargo test -p zae-tunnel` or `cargo install zae-tunnel`.
        let mut words = before[..path_start]
            .split_whitespace()
            .rev()
            .map(|it| it.trim_start_matches('`'));
        let packaged = match (words.next(), words.next()) {
            (Some("install"), Some("cargo")) => true,
            (Some(it), _) => PACKAGE_OPTIONS.contains(&it),
            _ => false,
        };
        let named = !joined && !packaged && after.starts_with(char::is_whitespace);
        let code = in_code(&before[..path_start], script);
        named
            .then(|| command_after(after, code, program))
            .into_iter()
            .flatten()
    })
}

/// Whether what follows is code: it starts a span in backticks, follows a prompt, a
/// variable set for the command or a workflow's `run:`, or starts a line of a script.
fn in_code(before: &str, script: bool) -> bool {
    let set = |last: &str| {
        last.split_once('=').is_some_and(|(name, _)| {
            name.starts_with(|it: char| it.is_ascii_uppercase())
                && name
                    .chars()
                    .all(|it| it.is_ascii_uppercase() || it.is_ascii_digit() || it == '_')
        })
    };
    before.ends_with('`')
        || before.ends_with("$ ")
        || before.trim_end().ends_with("run:")
        || (script && before.trim().is_empty())
        || (before.ends_with(char::is_whitespace)
            && before.split_whitespace().next_back().is_some_and(set))
}

/// Where the command after the program's name ends: at a span's end, a comment, or what
/// joins it to another command. An angle bracket around a placeholder does not end it.
fn end_of(after: &str) -> usize {
    let mut last = ' ';
    for (at, it) in after.char_indices() {
        let next = after[at + it.len_utf8()..].chars().next();
        let ends = match it {
            '`' | '#' | ';' | '|' | '&' | ')' | '\\' => true,
            '<' => !next.is_some_and(|it| it.is_alphabetic() || it == '['),
            '>' => last.is_whitespace() || last == '-' || last == '>',
            _ => false,
        };
        if ends {
            return at;
        }
        last = it;
    }
    after.len()
}

/// What is wrong with the command spelled after the program's name.
fn command_after(after: &str, code: bool, program: &clap::Command) -> Vec<Wrong> {
    let mut found = Vec::new();
    let mut command = program;
    let mut path = vec![PROGRAM.to_owned()];
    let mut picking = true;
    for token in after[..end_of(after)].split_whitespace() {
        let word = token.trim_end_matches(['"', '\'', ',', '.', ':', ']']);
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
                found.push(Wrong {
                    spelled: format!("{} --{option}", shown()),
                    why: format!("`{}` has no option --{option}", shown()),
                });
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
        // After a group's name, prose goes on with no other word than its commands.
        let in_group = path.len() > 1;
        let why = match REMOVED.contains(&tried.as_str()) {
            true => Some("ADR 0006 removed it, with no alias".to_owned()),
            false => (code || in_group).then(|| format!("`{}` has no command {word}", shown())),
        };
        found.extend(why.map(|why| Wrong {
            spelled: format!("{PROGRAM} {tried}"),
            why,
        }));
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
        // One deleted and not yet staged is gone, and one with a zero byte is no text.
        let Ok(bytes) = fs::read(root.join(&path)) else {
            continue;
        };
        if bytes.contains(&0) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        for (number, it) in wrong_in(&path, &text, &program) {
            wrong.push(format!("{path}:{number}: `{}`: {}", it.spelled, it.why));
        }
    }
    assert!(
        wrong.is_empty(),
        "these name a command that the program does not have:\n{}",
        wrong.join("\n")
    );
}

/// What the text of a file of that path spells wrong, each with its line's number.
fn spelled_in(path: &str, text: &str) -> Vec<(usize, String)> {
    let program = Arguments::command();
    let found = wrong_in(path, text, &program).into_iter();
    found.map(|(number, it)| (number, it.spelled)).collect()
}

/// What a line of a page spells wrong.
fn spelled(line: &str) -> Vec<String> {
    let found = spelled_in("page.md", line).into_iter();
    found.map(|(_, it)| it).collect()
}

#[test]
fn a_removed_command_is_found_in_prose_code_and_messages() {
    let cases = [
        (
            "On the device, run `zae-tunnel register` and paste the code.",
            "zae-tunnel register",
        ),
        (
            "\"not signed in\\nTo sign in: zae-tunnel sign-in https://x\"",
            "zae-tunnel sign-in",
        ),
        (
            "ZAE_TUNNEL_CONFIG_DIR=$device zae-tunnel mapping add home web 8080",
            "zae-tunnel mapping",
        ),
        (
            "Made by `zae-tunnel service install`",
            "zae-tunnel service install",
        ),
        (
            "the zae-tunnel service uninstall command",
            "zae-tunnel service uninstall",
        ),
        ("- zae-tunnel register", "zae-tunnel register"),
        ("sudo -E zae-tunnel register", "zae-tunnel register"),
        ("zae-tunnel\tregister", "zae-tunnel register"),
        ("target/release/zae-tunnel register", "zae-tunnel register"),
    ];
    for (line, wrong) in cases {
        assert_eq!(spelled(line), [wrong], "{line}");
    }
}

#[test]
fn in_code_any_word_that_is_no_command_is_found_and_so_is_an_option_no_command_has() {
    let cases = [
        ("`zae-tunnel frobnicate desk`", "zae-tunnel frobnicate"),
        ("$ zae-tunnel agent start-now", "zae-tunnel agent start-now"),
        (
            "`zae-tunnel connect desk web --broker https://x`",
            "zae-tunnel connect --broker",
        ),
        (
            "zae-tunnel list \"$URL\" --tunnels",
            "zae-tunnel list --tunnels",
        ),
        (
            "`zae-tunnel connect <tunnel> --brokr x`",
            "zae-tunnel connect --brokr",
        ),
        (
            "`./target/debug/zae-tunnel frobnicate`",
            "zae-tunnel frobnicate",
        ),
        (
            "      - run: zae-tunnel frobnicate",
            "zae-tunnel frobnicate",
        ),
        (
            "To choose one: zae-tunnel auth swich BROKER",
            "zae-tunnel auth swich",
        ),
    ];
    for (line, wrong) in cases {
        assert_eq!(spelled(line), [wrong], "{line}");
    }
    assert_eq!(
        spelled_in("scripts/x.sh", "  zae-tunnel frobnicate desk"),
        [(1, "zae-tunnel frobnicate".to_owned())]
    );
}

#[test]
fn a_command_that_goes_on_in_the_next_line_is_read_whole() {
    let message = "        \"To choose one: zae-tunnel \\\n            auth swich BROKER\"";
    assert_eq!(
        spelled_in("auth.rs", message),
        [(1, "zae-tunnel auth swich".to_owned())]
    );
    let comment = "// the command line's example: `zae-tunnel\n//    frobnicate` and `curl`";
    assert_eq!(
        spelled_in("run.mjs", comment),
        [(1, "zae-tunnel frobnicate".to_owned())]
    );
    let shell = "zae-tunnel connect desk \\\n  web --brokr x\nzae-tunnel register";
    assert_eq!(
        spelled_in("page.md", shell),
        [
            (1, "zae-tunnel connect --brokr".to_owned()),
            (3, "zae-tunnel register".to_owned()),
        ]
    );
}

#[test]
fn a_line_kept_on_purpose_keeps_only_itself() {
    let file = "packages/zae-tunnel/src/sign-in.ts";
    let text = "    this.#key = `zae-tunnel sign-in ${this.broker}`;\n\
                throw new Error(\"run `zae-tunnel sign-in` first\");";
    assert_eq!(
        spelled_in(file, text),
        [(2, "zae-tunnel sign-in".to_owned())]
    );
}

#[test]
fn a_command_the_program_has_and_prose_that_names_none_pass() {
    let lines = [
        "zae-tunnel reaches a local port on a device through AWS Systems Manager sessions.",
        "pnpm --filter @zeroae/zae-tunnel build",
        "a zae-tunnel-agent run, and zae-tunnel's own",
        "ZAE_TUNNEL_CONFIG_DIR=$device zae-tunnel agent set --rate-cap 1000000       # it prints",
        "sleep 10; ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel list \"$URL\" --json    # home, web",
        "\"To sign in: zae-tunnel auth \\\n                    login {shown}\"",
        "`zae-tunnel connect \"$URL/home\" http:8080 --save --rate-cap 1 --address 127.0.0.1`",
        "`zae-tunnel --version`, `zae-tunnel service set --help`",
        "its console window starts `zae-tunnel agent agent` without one",
        "cargo test -p zae-tunnel --test installed --locked -- --ignored",
        "cargo install zae-tunnel --locked --version 0.2.0-rc.1",
        "install the program: `cargo install zae-tunnel --locked`, then",
        "<!-- Made by `zae-tunnel agent install`. To undo it: zae-tunnel agent uninstall -->",
        ".ends_with(\"/zae-tunnel agent run\")",
        "zae-tunnel service add home echo <the port of the test app's echo> > out",
        "gh secret set AWS_DEPLOY_ROLE_ARN --repo zeroae/zae-tunnel --body \"<the ARN>\"",
    ];
    for line in lines {
        assert_eq!(spelled(line), Vec::<String>::new(), "{line}");
    }
}
