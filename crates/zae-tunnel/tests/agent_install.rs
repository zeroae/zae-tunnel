//! The start at login on Linux, against stand-ins for systemd's tools and in a home of
//! its own: nothing here reaches the systemd of the person who runs it.
#![cfg(target_os = "linux")]

use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

use tempfile::TempDir;
use zae_tunnel_agent::Lock;

/// What each of systemd's tools does here: it writes down what it is asked, and keeps
/// what it would keep in files beside it, `active` for the agent's unit and `old-active`
/// for the unit of its old name. A file `refuse-<verb>` makes it refuse.
const TOOL: &str = r#"#!/bin/sh
cd "${0%/*}" || exit 9
echo "${0##*/} $*" >> calls
for word in "$@"; do
  if [ -e "refuse-$word" ]; then read -r reason < "refuse-$word"; echo "$reason" >&2; exit 1; fi
  last=$word
done
if [ -e gone ] && [ "$1" = --user ]; then echo "Failed to connect to bus" >&2; exit 1; fi
active=active
if [ "$last" = zae-tunnel.service ]; then active=old-active; fi
case "$*" in
  "--user is-active "*) [ -e $active ] ;;
  "--user show zae-tunnel-agent.service "*)
    if [ -e active ]; then echo ActiveState=active; else echo ActiveState=inactive; fi
    if [ -e fragment ]; then read -r path < fragment; echo "FragmentPath=$path"; fi ;;
  "--user start "*|"--user restart "*) : > $active ;;
  "--user stop "*)
    if [ ! -e $active ]; then echo "Unit $last not loaded." >&2; exit 5; fi
    /bin/rm -f $active ;;
  "--user disable --quiet --now "*) /bin/rm -f $active ;;
  "show-user "*) if [ -e linger ]; then echo yes; else echo no; fi ;;
  "enable-linger "*) : > linger ;;
  "disable-linger "*)
    /bin/rm -f linger
    if [ -e logged-out ]; then : > gone; fi ;;
esac
"#;

/// A person's home, and the tools in their `PATH`.
struct Person {
    home: TempDir,
    program: PathBuf,
}

/// What a run printed, and whether it succeeded.
#[derive(Debug)]
struct Run {
    succeeded: bool,
    stdout: String,
    stderr: String,
}

impl Person {
    fn new() -> Person {
        let home = tempfile::tempdir().unwrap();
        let tools = home.path().join("tools");
        fs::create_dir(&tools).unwrap();
        for tool in ["systemctl", "loginctl"] {
            let text = tools.join("text");
            fs::write(&text, TOOL).unwrap();
            executable(&text, &tools.join(tool));
        }
        Person {
            home,
            program: env!("CARGO_BIN_EXE_zae-tunnel").into(),
        }
    }

    /// The program with nothing of this process's environment, so with no systemd to
    /// find but the stand-in.
    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(&self.program);
        command
            .args(arguments)
            .env_clear()
            .env("HOME", self.home.path())
            .env("PATH", self.tools())
            .stdin(Stdio::null());
        command
    }

    fn agent(&self, verb: &str) -> Run {
        let Output {
            status,
            stdout,
            stderr,
        } = self.command(&["agent", verb]).output().unwrap();
        Run {
            succeeded: status.success(),
            stdout: String::from_utf8(stdout).unwrap(),
            stderr: String::from_utf8(stderr).unwrap(),
        }
    }

    fn tools(&self) -> PathBuf {
        self.home.path().join("tools")
    }

    fn unit(&self) -> PathBuf {
        let units = self.home.path().join(".config/systemd/user");
        units.join("zae-tunnel-agent.service")
    }

    /// Has a tool refuse what it is asked with this word.
    fn refuse(&self, word: &str, reason: &str) {
        let file = self.tools().join(format!("refuse-{word}"));
        fs::write(file, format!("{reason}\n")).unwrap();
    }

    /// What the tools were asked since the last time this was asked.
    fn calls(&self) -> Vec<String> {
        let file = self.tools().join("calls");
        let calls = fs::read_to_string(&file).unwrap_or_default();
        let _ = fs::remove_file(&file);
        calls.lines().map(str::to_owned).collect()
    }
}

/// Copies a file that is to be run. Another process does, since a file that this one
/// writes is open for a moment in what its other threads start, and cannot be run then.
fn executable(from: &Path, to: &Path) {
    let mut install = Command::new("install");
    let copied = install.args(["-m", "755"]).args([from, to]).status();
    assert!(copied.unwrap().success());
}

fn me(home: &Path) -> u32 {
    fs::metadata(home).unwrap().uid()
}

#[test]
fn the_agent_is_made_a_systemd_unit_of_the_persons_own() {
    let person = Person::new();
    let home = person.home.path().display();
    let uid = me(person.home.path());

    let run = person.agent("install");

    assert!(run.succeeded, "{run:?}");
    assert_eq!(run.stderr, "");
    assert_eq!(
        run.stdout,
        format!(
            "The agent runs now, and starts when you log in.\n\
             \x20 program: {program}\n\
             \x20 unit: {home}/.config/systemd/user/zae-tunnel-agent.service\n\
             \x20 logs: journalctl --user --unit zae-tunnel-agent.service\n\
             \x20 lingering: turned on, so the agent starts when this machine does, and runs on \
             when you log out\n\
             To undo this: zae-tunnel agent uninstall\n",
            program = person.program.display(),
        )
    );
    assert_eq!(
        fs::read_to_string(person.unit()).unwrap(),
        format!(
            "# Made by `zae-tunnel agent install`. To undo it: zae-tunnel agent uninstall\n\
             [Unit]\n\
             Description=zae-tunnel: the agent of this machine\n\
             \n\
             [Service]\n\
             Type=exec\n\
             ExecStart=\"{program}\" agent run\n\
             Environment=\"ZAE_TUNNEL_CONFIG_DIR={home}/.config/zae-tunnel\"\n\
             Restart=on-failure\n\
             RestartSec=10\n\
             \n\
             [Install]\n\
             WantedBy=default.target\n\
             \n\
             [X-zae-tunnel]\n\
             Lingering=turned on\n",
            program = person.program.display(),
        )
    );
    assert_eq!(
        person.calls(),
        [
            "systemctl --user show-environment".to_owned(),
            "systemctl --user is-active --quiet zae-tunnel-agent.service".to_owned(),
            format!("loginctl show-user {uid} --property=Linger --value"),
            format!("loginctl enable-linger --no-ask-password {uid}"),
            "systemctl --user daemon-reload".to_owned(),
            "systemctl --user enable --quiet zae-tunnel-agent.service".to_owned(),
            "systemctl --user start zae-tunnel-agent.service".to_owned(),
        ]
    );
}

/// The program's and the folder's path are each read by systemd, by its own rules.
#[test]
fn a_path_of_any_letters_is_the_same_path_to_systemd() {
    for (name, program, folder) in [
        (
            "a b%n&é$x=1",
            "\"{home}/a b%%n&é$x=1/zae-tunnel\" agent run",
            "{home}/a b%%n&é$x=1",
        ),
        // systemd refuses a program with one of these, so a shell becomes the program.
        (
            "'q' \"$x\" %n \\n",
            r#"/bin/sh -c "exec \"$$0\" agent run" "{home}/'q' \"$$x\" %%n \\n/zae-tunnel""#,
            r#"{home}/'q' \"$x\" %%n \\n"#,
        ),
    ] {
        let mut person = Person::new();
        let folder_of_it = person.home.path().join(name);
        fs::create_dir(&folder_of_it).unwrap();
        let moved = folder_of_it.join("zae-tunnel");
        executable(&person.program, &moved);
        person.program = moved;
        let output = person
            .command(&["agent", "install"])
            .env("ZAE_TUNNEL_CONFIG_DIR", &folder_of_it)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");

        let unit = fs::read_to_string(person.unit()).unwrap();
        let home = person.home.path().to_str().unwrap();
        let program = format!("ExecStart={}\n", program.replace("{home}", home));
        let folder = folder.replace("{home}", home);
        let folder = format!("Environment=\"ZAE_TUNNEL_CONFIG_DIR={folder}\"\n");
        assert!(unit.contains(&program), "{unit}");
        assert!(unit.contains(&folder), "{unit}");
    }
}

#[test]
fn lingering_that_is_on_already_is_left_as_it_is() {
    let person = Person::new();
    fs::write(person.tools().join("linger"), "").unwrap();

    let run = person.agent("install");

    assert!(run.succeeded, "{run:?}");
    let said = "  lingering: on already, so the agent starts when this machine does, and runs on \
                when you log out\n";
    assert!(run.stdout.contains(said), "{run:?}");
    let asked = person.calls().join("\n");
    assert!(!asked.contains("enable-linger"), "{asked}");
}

#[test]
fn where_lingering_is_not_allowed_the_output_says_that_the_agent_stops_at_logout() {
    let person = Person::new();
    let uid = me(person.home.path());
    person.refuse("show-user", "User ID is not logged in or lingering");
    person.refuse("enable-linger", "Could not enable linger: Access denied");

    let run = person.agent("install");

    assert!(run.succeeded, "{run:?}");
    let said = format!(
        "  lingering: off, so the agent stops when you log out. This system does not let you \
         turn it on (loginctl: Could not enable linger: Access denied); an administrator can: \
         loginctl enable-linger {uid}\n"
    );
    assert!(run.stdout.contains(&said), "{run:?}");
    assert!(person.unit().exists());
    // Nothing of ours to turn off.
    person.calls();
    assert!(person.agent("uninstall").succeeded);
    let asked = person.calls().join("\n");
    assert!(!asked.contains("linger"), "{asked}");
}

#[test]
fn with_no_systemd_manager_of_the_persons_own_nothing_is_installed() {
    let person = Person::new();
    person.refuse(
        "show-environment",
        "Failed to connect to bus: No medium found",
    );
    let run = person.agent("install");
    assert!(!run.succeeded, "{run:?}");
    assert_eq!(run.stdout, "");
    assert_eq!(
        run.stderr,
        "you have no systemd manager of your own here, so the agent cannot start when you log \
         in: systemctl: Failed to connect to bus: No medium found\n\
         To run it in the foreground: zae-tunnel agent run\n"
    );
    assert!(!person.home.path().join(".config").exists());
    // Nor with no systemd at all.
    fs::remove_file(person.tools().join("systemctl")).unwrap();
    let run = person.agent("install");
    assert!(!run.succeeded);
    assert!(run.stderr.contains("systemctl: No such file"), "{run:?}");
    assert!(!person.home.path().join(".config").exists());
}

#[test]
fn a_second_command_removes_all_that_the_first_installed() {
    let person = Person::new();
    let uid = me(person.home.path());
    assert!(person.agent("install").succeeded);
    person.calls();

    let run = person.agent("uninstall");

    assert!(run.succeeded, "{run:?}");
    assert_eq!(run.stderr, "");
    assert_eq!(
        run.stdout,
        format!(
            "The agent is stopped, and no longer starts when you log in.\n\
             \x20 removed: {}\n\
             \x20 lingering: turned off, as it was before\n",
            person.unit().display()
        )
    );
    assert!(!person.unit().exists());
    assert!(!person.tools().join("active").exists());
    assert!(!person.tools().join("linger").exists());
    assert_eq!(
        person.calls(),
        [
            "systemctl --user show-environment".to_owned(),
            "systemctl --user disable --quiet --now zae-tunnel-agent.service".to_owned(),
            format!("loginctl disable-linger --no-ask-password {uid}"),
            "systemctl --user daemon-reload".to_owned(),
            "systemctl --user reset-failed --quiet zae-tunnel-agent.service".to_owned(),
        ]
    );

    let again = person.agent("uninstall");
    assert!(again.succeeded, "{again:?}");
    assert_eq!(
        again.stdout,
        "Nothing is installed: the agent does not start when you log in.\n"
    );
    let asked = person.calls();
    assert!(
        asked.iter().all(|call| call.contains(" show ")),
        "{asked:?}"
    );
}

/// The manager of a person who is not logged in ends as their lingering does.
#[test]
fn a_manager_that_ends_with_the_lingering_is_no_failure() {
    let person = Person::new();
    assert!(person.agent("install").succeeded);
    fs::write(person.tools().join("logged-out"), "").unwrap();

    let run = person.agent("uninstall");

    assert!(run.succeeded, "{run:?}");
    assert!(run.stdout.contains("  lingering: turned off"), "{run:?}");
    assert!(!person.unit().exists());
    let again = person.agent("uninstall");
    let nothing = again.stdout.starts_with("Nothing is installed");
    assert!(nothing, "{again:?}");
}

/// The file of one that runs, or that is to start, may be gone.
#[test]
fn an_agent_without_its_file_is_removed_whole() {
    let wanted = |person: &Person| {
        let wanted = person.unit().with_file_name("default.target.wants");
        fs::create_dir_all(&wanted).unwrap();
        wanted.join("zae-tunnel-agent.service")
    };
    for (runs, starts) in [(true, true), (true, false), (false, true)] {
        let person = Person::new();
        assert!(person.agent("install").succeeded);
        let link = wanted(&person);
        if starts {
            std::os::unix::fs::symlink(person.unit(), &link).unwrap();
        }
        if !runs {
            fs::remove_file(person.tools().join("active")).unwrap();
        }
        fs::remove_file(person.unit()).unwrap();
        person.calls();

        let run = person.agent("uninstall");

        assert!(run.succeeded, "{run:?}");
        // Whether it was turned on by us, the file said.
        let left = "  lingering: left as it is";
        assert!(run.stdout.contains(left), "{run:?}");
        assert!(!person.tools().join("active").exists());
        assert!(!link.is_symlink());
        let asked = person.calls().join("\n");
        assert!(asked.contains("--user daemon-reload"), "{asked}");
    }

    // One that systemd has from elsewhere is none of ours, nor is a link to it.
    let person = Person::new();
    let theirs = "/usr/lib/systemd/user/zae-tunnel-agent.service";
    fs::write(person.tools().join("active"), "").unwrap();
    fs::write(person.tools().join("fragment"), format!("{theirs}\n")).unwrap();
    let link = wanted(&person);
    std::os::unix::fs::symlink(theirs, &link).unwrap();
    let run = person.agent("uninstall");
    assert!(run.stdout.starts_with("Nothing is installed"), "{run:?}");
    assert!(person.tools().join("active").exists());
    assert!(link.is_symlink());
}

/// The unit as releases before `agent run` made it, under the name it had then.
fn old_unit(person: &Person, made_by: &str) -> PathBuf {
    let old = person.unit().with_file_name("zae-tunnel.service");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    let text = format!(
        "# Made by `zae-tunnel {made_by}`. To undo it: zae-tunnel {made_by}\n\
         [Service]\n\
         ExecStart=\"{}\" run\n\
         \n\
         [X-zae-tunnel]\n\
         Lingering=turned on\n",
        person.program.display(),
    );
    fs::write(&old, text).unwrap();
    // It runs, with the lingering that it turned on.
    fs::write(person.tools().join("old-active"), "").unwrap();
    fs::write(person.tools().join("linger"), "").unwrap();
    old
}

#[test]
fn an_install_replaces_the_agent_installed_under_its_old_name_and_leaves_one() {
    for made_by in ["agent install", "service install"] {
        let person = Person::new();
        let old = old_unit(&person, made_by);

        let run = person.agent("install");

        assert!(run.succeeded, "{run:?}");
        assert_eq!(run.stderr, "");
        let replaced = format!(
            "\n  replaced: {}, the agent's unit before it was renamed\n",
            old.display()
        );
        assert!(run.stdout.contains(&replaced), "{made_by}: {run:?}");
        assert!(!old.exists(), "{made_by}");
        assert!(!person.tools().join("old-active").exists(), "{made_by}");
        assert!(person.tools().join("active").exists(), "{made_by}");
        let asked = person.calls().join("\n");
        assert!(
            asked.contains("systemctl --user disable --quiet --now zae-tunnel.service\n"),
            "{asked}"
        );
        let units = fs::read_dir(old.parent().unwrap()).unwrap();
        let units: Vec<_> = units.map(|it| it.unwrap().file_name()).collect();
        assert_eq!(units, ["zae-tunnel-agent.service"], "{made_by}");

        // The lingering that the old one turned on is the new one's to turn off.
        let removed = person.agent("uninstall");
        assert!(removed.succeeded, "{removed:?}");
        let said = "  lingering: turned off, as it was before\n";
        assert!(removed.stdout.contains(said), "{removed:?}");
        assert!(!person.tools().join("linger").exists());
    }
}

#[test]
fn a_unit_of_the_old_name_that_is_somebody_elses_is_left_alone() {
    let person = Person::new();
    let old = person.unit().with_file_name("zae-tunnel.service");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    let theirs = "[Service]\nExecStart=/bin/true\n";
    fs::write(&old, theirs).unwrap();

    let run = person.agent("install");

    assert!(run.succeeded, "{run:?}");
    assert!(!run.stdout.contains("replaced"), "{run:?}");
    assert_eq!(fs::read_to_string(&old).unwrap(), theirs);
    assert!(!person.calls().join("\n").contains("zae-tunnel.service"));
}

#[test]
fn an_uninstall_removes_the_agent_installed_under_its_old_name_too() {
    let person = Person::new();
    let old = old_unit(&person, "agent install");

    let run = person.agent("uninstall");

    assert!(run.succeeded, "{run:?}");
    assert_eq!(
        run.stdout,
        format!(
            "The agent is stopped, and no longer starts when you log in.\n\
             \x20 removed: {}\n\
             \x20 lingering: turned off, as it was before\n",
            old.display()
        )
    );
    assert!(!old.exists());
    assert!(!person.tools().join("old-active").exists());
    assert!(!person.tools().join("linger").exists());
}

#[test]
fn lingering_that_was_on_before_stays_on() {
    let person = Person::new();
    fs::write(person.tools().join("linger"), "").unwrap();
    assert!(person.agent("install").succeeded);

    let run = person.agent("uninstall");

    assert!(run.succeeded, "{run:?}");
    assert!(
        run.stdout.contains("  lingering: left as it is\n"),
        "{run:?}"
    );
    assert!(person.tools().join("linger").exists());
}

#[test]
fn a_second_install_interrupts_nothing_and_still_knows_that_lingering_was_off() {
    let mut person = Person::new();
    assert!(person.agent("install").succeeded);
    let unit = fs::read_to_string(person.unit()).unwrap();
    person.calls();

    let again = person.agent("install");

    assert!(again.succeeded, "{again:?}");
    assert!(again.stdout.starts_with("The agent runs now,"), "{again:?}");
    assert_eq!(fs::read_to_string(person.unit()).unwrap(), unit);
    let asked = person.calls().join("\n");
    assert!(!asked.contains("restart"), "{asked}");

    // Another program is another unit, which a running agent is not.
    let moved = person.home.path().join("moved");
    executable(&person.program, &moved);
    person.program = moved;
    assert!(person.agent("install").succeeded);
    let asked = person.calls().join("\n");
    assert!(
        asked.contains("--user restart zae-tunnel-agent.service"),
        "{asked}"
    );

    assert!(person.agent("uninstall").succeeded);
    assert!(!person.tools().join("linger").exists());
}

#[test]
fn an_agent_that_cannot_start_leaves_nothing_installed() {
    let person = Person::new();
    person.refuse("start", "Unit zae-tunnel-agent.service failed to load");

    let run = person.agent("install");

    assert!(!run.succeeded, "{run:?}");
    assert_eq!(
        run.stderr,
        "systemctl: Unit zae-tunnel-agent.service failed to load\n"
    );
    assert!(!person.unit().exists());
    assert!(!person.tools().join("linger").exists());
    let asked = person.calls().join("\n");
    assert!(asked.contains("disable --quiet --now"), "{asked}");
}

#[test]
fn a_unit_of_somebody_elses_making_is_left_alone() {
    let person = Person::new();
    let theirs = "[Service]\nExecStart=/bin/true\n";
    fs::create_dir_all(person.unit().parent().unwrap()).unwrap();
    fs::write(person.unit(), theirs).unwrap();
    for verb in ["install", "uninstall"] {
        let run = person.agent(verb);
        assert!(!run.succeeded, "{run:?}");
        assert_eq!(
            run.stderr,
            format!(
                "{}: `zae-tunnel agent install` did not make this file, so it is left as it is\n",
                person.unit().display()
            )
        );
        assert_eq!(fs::read_to_string(person.unit()).unwrap(), theirs);
    }
    assert!(!person.calls().join("\n").contains("enable"));
}

/// systemd tries again until the other one is stopped.
#[test]
fn an_agent_in_the_foreground_is_told_of() {
    let person = Person::new();
    let folder = person.home.path().join(".config/zae-tunnel");
    let other = Lock::take(&folder.join("agent.lock")).unwrap();

    let run = person.agent("install");

    assert!(run.succeeded, "{run:?}");
    assert!(
        run.stdout.starts_with(
            "The agent starts when you log in.\n\
             Another agent runs already: stop it, and this one runs within seconds.\n"
        ),
        "{run:?}"
    );
    // One that the unit started is no other.
    let again = person.agent("install");
    assert!(again.stdout.starts_with("The agent runs now,"), "{again:?}");
    drop(other);
}

/// So that a second attempt still knows that it was us who turned it on.
#[test]
fn lingering_that_cannot_be_turned_off_is_said_and_not_forgotten() {
    let person = Person::new();
    assert!(person.agent("install").succeeded);
    person.refuse("disable-linger", "Access denied");

    let run = person.agent("uninstall");
    assert!(!run.succeeded, "{run:?}");
    assert_eq!(run.stderr, "loginctl: Access denied\n");

    fs::remove_file(person.tools().join("refuse-disable-linger")).unwrap();
    let again = person.agent("uninstall");
    assert!(again.succeeded, "{again:?}");
    assert!(!person.tools().join("linger").exists());
    assert!(!person.unit().exists());
}

#[test]
fn a_unit_that_cannot_be_written_leaves_nothing_set() {
    let person = Person::new();
    // A folder is where the unit is written first.
    fs::create_dir_all(person.unit().with_extension("service.new")).unwrap();
    person.refuse(
        "disable",
        "Unit file zae-tunnel-agent.service does not exist",
    );

    let run = person.agent("install");

    assert!(!run.succeeded, "{run:?}");
    assert!(run.stderr.contains("zae-tunnel-agent.service: "), "{run:?}");
    assert!(!person.tools().join("linger").exists());
    assert!(!person.unit().exists());
}

#[test]
fn lingering_is_off_again_where_the_unit_of_a_second_install_cannot_be_written() {
    let person = Person::new();
    let linger = person.tools().join("linger");
    fs::write(&linger, "").unwrap();
    assert!(person.agent("install").succeeded);
    fs::remove_file(&linger).unwrap();
    fs::create_dir_all(person.unit().with_extension("service.new")).unwrap();

    let run = person.agent("install");

    assert!(!run.succeeded, "{run:?}");
    assert!(!linger.exists());
    assert!(person.unit().exists());
}

#[test]
fn agent_status_says_whether_the_agent_is_installed() {
    let person = Person::new();
    let home = person.home.path().display();
    let not_installed = "It is not installed, so it does not start when you log in. To install \
                         it: zae-tunnel agent install\n";
    let second = |run: Run| {
        assert!(run.succeeded && run.stderr.is_empty(), "{run:?}");
        let mut lines = run.stdout.split_inclusive('\n').skip(1);
        let installed = lines.next().unwrap_or_default().to_owned();
        match installed.starts_with("It is installed") {
            true => installed + lines.next().unwrap_or_default(),
            false => installed,
        }
    };

    assert_eq!(second(person.agent("status")), not_installed);
    assert!(person.agent("install").succeeded);
    person.calls();
    assert_eq!(
        second(person.agent("status")),
        format!(
            "It is installed, and starts when you log in.\n\
             \x20 unit: {home}/.config/systemd/user/zae-tunnel-agent.service\n"
        )
    );
    // It changes nothing of systemd's.
    assert_eq!(person.calls(), Vec::<String>::new());
    assert!(person.agent("uninstall").succeeded);
    assert_eq!(second(person.agent("status")), not_installed);
}
