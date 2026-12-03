//! macOS: a LaunchAgent of the person's own.

use std::{
    fs::{self, File},
    io,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use rustix::process::getuid;

use super::{Agent, Installed, MADE, State, ask, failed, made, make, remove, shown};
use crate::plain;

const LABEL: &str = "com.zeroae.zae-tunnel";

pub fn install(agent: &Agent) -> Result<Installed, String> {
    Launchd::of_this_person()?.install(agent)
}

pub fn uninstall() -> Result<Option<Vec<String>>, String> {
    Launchd::of_this_person()?.uninstall()
}

/// The system's launchd, and where the person's files are.
struct Launchd {
    tool: PathBuf,
    home: PathBuf,
    /// How long the agent may take to stop.
    patience: Duration,
}

impl Launchd {
    fn of_this_person() -> Result<Launchd, String> {
        Ok(Launchd {
            tool: "launchctl".into(),
            home: dirs::home_dir().ok_or("no home folder is known")?,
            // launchd itself ends it after 20 seconds.
            patience: Duration::from_secs(30),
        })
    }

    fn install(&self, agent: &Agent) -> Result<Installed, String> {
        let (plist, log) = (self.plist(), self.log());
        let text = job(agent, &log)?;
        let before = made(&plist)?;
        let loaded = self.loaded();
        let runs = loaded == Some(Loaded::Running);
        self.enable()?;
        let started = if loaded.is_some() && before.as_ref() == Some(&text) {
            private(&log).map_err(failed(&log)).and_then(|()| {
                if !runs {
                    self.launchctl(&["kickstart", &target()])?;
                }
                Ok(true)
            })
        } else {
            self.load(loaded.is_some(), &plist, &text, &log)
        };
        let started = started.inspect_err(|_| {
            if before.is_none() {
                // What failed is said, and not what fails after it.
                let _ = self.remove();
            }
        })?;
        Ok(Installed {
            state: match (started, runs) {
                (false, _) => State::AtLogin,
                (true, false) => State::Started,
                (true, true) => State::Running,
            },
            set: vec![
                format!("LaunchAgent: {}", shown(&plist)),
                format!("logs: {}", shown(&log)),
            ],
        })
    }

    /// Turns the agent on, where a person turned it off: it would start no more than
    /// before.
    fn enable(&self) -> Result<(), String> {
        // With no domain to ask, what cannot be known is left.
        let said = self.launchctl(&["print-disabled", &screen()]);
        let off = [
            format!("\"{LABEL}\" => disabled"),
            // As older releases say it.
            format!("\"{LABEL}\" => true"),
        ];
        let said = said.unwrap_or_default();
        if said
            .lines()
            .any(|line| off.iter().any(|off| line.trim() == off))
        {
            self.launchctl(&["enable", &target()])?;
        }
        Ok(())
    }

    /// Has launchd start this job, in place of one that is loaded. `false` where it is
    /// to start only when the person logs in at the screen.
    fn load(&self, loaded: bool, plist: &Path, text: &str, log: &Path) -> Result<bool, String> {
        if loaded {
            self.stop()?;
        }
        make(plist, text)?;
        // launchd takes no file that others could write to.
        let mode = fs::Permissions::from_mode(0o644);
        fs::set_permissions(plist, mode).map_err(failed(plist))?;
        // Before launchd makes one that anybody could read.
        private(log).map_err(failed(log))?;
        let file = super::text(plist)?;
        match self.launchctl(&["bootstrap", &screen(), file]) {
            Ok(_) => Ok(true),
            Err(error) => match self.launchctl(&["print", &screen()]) {
                Ok(_) => Err(error),
                Err(_) => Ok(false),
            },
        }
    }

    fn uninstall(&self) -> Result<Option<Vec<String>>, String> {
        let file = made(&self.plist())?;
        let loaded = self.loaded();
        if file.is_none() && loaded.is_none() {
            return Ok(None);
        }
        if loaded.is_some() {
            self.stop()?;
        }
        self.remove()?;
        Ok(Some(vec![
            format!("removed: {}", shown(&self.plist())),
            format!("removed: {}", shown(&self.log())),
        ]))
    }

    /// Removes the files.
    fn remove(&self) -> Result<(), String> {
        let log = self.log();
        remove(&self.plist())?;
        remove(&log)?;
        if let Some(folder) = log.parent() {
            // Where nothing else is in it.
            let _ = fs::remove_dir(folder);
        }
        Ok(())
    }

    /// Whether launchd has the agent.
    fn loaded(&self) -> Option<Loaded> {
        let said = self.launchctl(&["print", &target()]).ok()?;
        let runs = said.lines().any(|line| line.trim() == "state = running");
        Some(if runs { Loaded::Running } else { Loaded::Not })
    }

    /// Has launchd stop the agent and forget it, which takes as long as the agent does.
    fn stop(&self) -> Result<(), String> {
        let asked = self.launchctl(&["bootout", &target()]);
        let until = Instant::now() + self.patience;
        while self.loaded().is_some() {
            if Instant::now() >= until {
                asked?;
                return Err("launchd does not stop the agent".into());
            }
            thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    }

    fn plist(&self) -> PathBuf {
        let folder = self.home.join("Library/LaunchAgents");
        folder.join(format!("{LABEL}.plist"))
    }

    fn log(&self) -> PathBuf {
        self.home.join("Library/Logs/zae-tunnel/agent.log")
    }

    fn launchctl(&self, arguments: &[&str]) -> Result<String, String> {
        ask(&self.tool, arguments)
    }
}

#[derive(PartialEq, Eq)]
enum Loaded {
    Running,
    Not,
}

/// The domain of who is logged in at the Mac's screen.
fn screen() -> String {
    format!("gui/{}", getuid().as_raw())
}

/// The agent in it.
fn target() -> String {
    format!("{}/{LABEL}", screen())
}

fn job(agent: &Agent, log: &Path) -> Result<String, String> {
    let program = escaped(&agent.program)?;
    let folder = escaped(&agent.folder)?;
    let log = escaped(log)?;
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- {MADE}. To undo it: zae-tunnel service uninstall -->
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{program}</string>
    <string>run</string>
  </array>
  <key>EnvironmentVariables</key>
  <dict>
    <key>ZAE_TUNNEL_CONFIG_DIR</key>
    <string>{folder}</string>
  </dict>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
  <key>StandardOutPath</key>
  <string>{log}</string>
  <key>StandardErrorPath</key>
  <string>{log}</string>
</dict>
</plist>
"#
    ))
}

/// A path as a text of the property list.
fn escaped(path: &Path) -> Result<String, String> {
    let path = super::text(path)?;
    if path.contains(char::is_control) {
        return Err(format!(
            "{}: a LaunchAgent cannot hold a path with a control character",
            plain(path),
        ));
    }
    let path = path.replace('&', "&amp;");
    Ok(path.replace('<', "&lt;").replace('>', "&gt;"))
}

/// Makes the file, its user's alone, where it and its folder are.
fn private(file: &Path) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
    }
    let opened = File::options()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(file)?;
    opened.set_permissions(fs::Permissions::from_mode(0o600))
}

#[cfg(test)]
mod tests {
    use std::{fs, os::unix::fs::MetadataExt, process::Command};

    use tempfile::TempDir;

    use super::{super::State, *};

    /// What stands in for `launchctl`. It writes down what it is asked, and keeps what
    /// is loaded. A file `refuse-<verb>` makes it refuse.
    const TOOL: &str = r#"#!/bin/sh
cd "${0%/*}" || exit 9
echo "$*" >> calls
if [ -e "refuse-$1" ]; then read -r reason < "refuse-$1"; echo "$reason" >&2; exit 5; fi
case "$1 $2" in
  "print "*/com.zeroae.zae-tunnel)
    [ -e loaded ] || exit 113
    if [ -e stopped ]; then echo "state = not running"; else echo "	state = running"; fi ;;
  "print "*) [ ! -e no-screen ] ;;
  "bootstrap "*)
    if [ -e no-screen ]; then echo "Bootstrap failed: 125" >&2; exit 125; fi
    if [ -e loaded ]; then echo "Bootstrap failed: 5" >&2; exit 5; fi
    : > loaded ;;
  "bootout "*) /bin/rm -f loaded ;;
  "kickstart "*) /bin/rm -f stopped ;;
  "print-disabled "*) if [ -e disabled ]; then read -r line < disabled; echo "$line"; fi ;;
  "enable "*) /bin/rm -f disabled ;;
esac
"#;

    struct Person {
        home: TempDir,
        launchd: Launchd,
    }

    impl Person {
        fn new() -> Person {
            let home = tempfile::tempdir().unwrap();
            let tool = home.path().join("launchctl");
            let text = home.path().join("text");
            fs::write(&text, TOOL).unwrap();
            // A file that this process writes is open for a moment in what its other
            // threads start, and cannot be run then.
            let mut install = Command::new("install");
            let copied = install.args(["-m", "755"]).args([&text, &tool]).status();
            assert!(copied.unwrap().success());
            let launchd = Launchd {
                tool,
                home: home.path().into(),
                patience: Duration::ZERO,
            };
            Person { home, launchd }
        }

        fn install(&self, program: &str) -> Result<Installed, String> {
            self.launchd.install(&Agent {
                program: program.into(),
                folder: "/Users/me/Library/Application Support/zae-tunnel".into(),
            })
        }

        fn plist(&self) -> PathBuf {
            let folder = self.home.path().join("Library/LaunchAgents");
            folder.join("com.zeroae.zae-tunnel.plist")
        }

        fn log(&self) -> PathBuf {
            self.home.path().join("Library/Logs/zae-tunnel/agent.log")
        }

        fn file(&self, name: &str) -> PathBuf {
            self.home.path().join(name)
        }

        fn uid(&self) -> u32 {
            fs::metadata(self.home.path()).unwrap().uid()
        }

        /// What was asked since the last time this was asked.
        fn calls(&self) -> Vec<String> {
            let calls = fs::read_to_string(self.file("calls")).unwrap_or_default();
            let _ = fs::remove_file(self.file("calls"));
            calls.lines().map(str::to_owned).collect()
        }
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn the_agent_is_made_a_launch_agent_with_a_log_that_only_its_person_reads() {
        let person = Person::new();
        let (uid, plist, log) = (person.uid(), person.plist(), person.log());

        let installed = person.install("/Users/me/a b/zae-tunnel").unwrap();

        assert!(installed.state == State::Started);
        assert_eq!(
            installed.set,
            [
                format!("LaunchAgent: {}", plist.display()),
                format!("logs: {}", log.display()),
            ]
        );
        assert_eq!(
            person.calls(),
            [
                format!("print gui/{uid}/com.zeroae.zae-tunnel"),
                format!("print-disabled gui/{uid}"),
                format!("bootstrap gui/{uid} {}", plist.display()),
            ]
        );
        assert_eq!(mode(&plist), 0o644);
        assert_eq!(mode(&log), 0o600);
        assert_eq!(mode(log.parent().unwrap()), 0o700);
        let log = log.display();
        assert_eq!(
            fs::read_to_string(&plist).unwrap(),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- Made by `zae-tunnel service install`. To undo it: zae-tunnel service uninstall -->
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>com.zeroae.zae-tunnel</string>
  <key>ProgramArguments</key>
  <array>
    <string>/Users/me/a b/zae-tunnel</string>
    <string>run</string>
  </array>
  <key>EnvironmentVariables</key>
  <dict>
    <key>ZAE_TUNNEL_CONFIG_DIR</key>
    <string>/Users/me/Library/Application Support/zae-tunnel</string>
  </dict>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
  <key>StandardOutPath</key>
  <string>{log}</string>
  <key>StandardErrorPath</key>
  <string>{log}</string>
</dict>
</plist>
"#
            )
        );
    }

    #[test]
    fn a_path_of_any_letters_is_the_same_path_in_the_property_list() {
        let person = Person::new();
        person
            .install(r#"/Users/me/a b%n&é"q"'p'<$x>\y/zae-tunnel"#)
            .unwrap();
        let text = fs::read_to_string(person.plist()).unwrap();
        let path = r#"<string>/Users/me/a b%n&amp;é"q"'p'&lt;$x&gt;\y/zae-tunnel</string>"#;
        assert!(text.contains(path), "{text}");

        // XML has no way to write it.
        let person = Person::new();
        let refused = person.install("/Users/me/a\u{7}/zae-tunnel").err();
        assert_eq!(
            refused.unwrap(),
            "/Users/me/a\\u{7}/zae-tunnel: a LaunchAgent cannot hold a path with a control \
             character"
        );
        assert!(!person.plist().exists());
    }

    #[test]
    fn a_second_install_interrupts_nothing_unless_it_is_of_another_program() {
        let person = Person::new();
        let uid = person.uid();
        let print = format!("print gui/{uid}/com.zeroae.zae-tunnel");
        let disabled = format!("print-disabled gui/{uid}");
        person.install("/zae-tunnel").unwrap();
        person.calls();

        let again = person.install("/zae-tunnel").unwrap();
        assert!(again.state == State::Running);
        assert_eq!(person.calls(), [print.clone(), disabled.clone()]);

        // Somebody stopped it meanwhile.
        fs::write(person.file("stopped"), "").unwrap();
        let again = person.install("/zae-tunnel").unwrap();
        assert!(again.state == State::Started);
        assert_eq!(
            person.calls(),
            [
                print.clone(),
                disabled.clone(),
                format!("kickstart gui/{uid}/com.zeroae.zae-tunnel"),
            ]
        );

        let moved = person.install("/moved/zae-tunnel").unwrap();
        assert!(moved.state == State::Running);
        assert_eq!(
            person.calls(),
            [
                print.clone(),
                disabled,
                format!("bootout gui/{uid}/com.zeroae.zae-tunnel"),
                print,
                format!("bootstrap gui/{uid} {}", person.plist().display()),
            ]
        );
        let text = fs::read_to_string(person.plist()).unwrap();
        assert!(
            text.contains("<string>/moved/zae-tunnel</string>"),
            "{text}"
        );
    }

    #[test]
    fn an_agent_that_was_turned_off_is_turned_on_by_each_install_and_no_other_is() {
        let uid = Person::new().uid();
        let enable = format!("enable gui/{uid}/com.zeroae.zae-tunnel");
        for (line, off) in [
            ("\"com.zeroae.zae-tunnel\" => disabled", true),
            // As older releases say it.
            ("\"com.zeroae.zae-tunnel\" => true", true),
            ("\"com.zeroae.zae-tunnel\" => enabled", false),
            ("\"com.zeroae.zae-tunnel\" => false", false),
            ("\"com.zeroae.zae-tunnel.other\" => disabled", false),
        ] {
            let person = Person::new();
            fs::write(person.file("disabled"), format!("{line}\n")).unwrap();
            person.install("/zae-tunnel").unwrap();
            let asked = person.calls();
            assert_eq!(asked.contains(&enable), off, "{line}: {asked:?}");
            let at = |verb| asked.iter().position(|call| call.starts_with(verb));
            assert!(at("enable ") < at("bootstrap "), "{asked:?}");

            // While it runs, too.
            fs::write(person.file("disabled"), format!("{line}\n")).unwrap();
            let again = person.install("/zae-tunnel").unwrap();
            assert!(again.state == State::Running);
            let asked = person.calls();
            assert_eq!(asked.contains(&enable), off, "{line}: {asked:?}");
        }
    }

    #[test]
    fn for_somebody_who_is_not_at_the_screen_it_starts_when_they_log_in_there() {
        let person = Person::new();
        fs::write(person.file("no-screen"), "").unwrap();

        let installed = person.install("/zae-tunnel").unwrap();

        assert!(installed.state == State::AtLogin);
        assert!(person.plist().exists());
        assert!(person.launchd.uninstall().unwrap().is_some());
        assert!(!person.plist().exists());
    }

    #[test]
    fn an_agent_that_launchd_refuses_leaves_nothing_installed() {
        let person = Person::new();
        fs::write(person.file("refuse-bootstrap"), "Bootstrap failed: 5\n").unwrap();

        let refused = person.install("/zae-tunnel").err();

        assert_eq!(refused.unwrap(), "launchctl: Bootstrap failed: 5");
        assert!(!person.plist().exists());
        assert!(!person.log().parent().unwrap().exists());
    }

    #[test]
    fn the_removal_stops_the_agent_and_leaves_no_file() {
        let person = Person::new();
        let uid = person.uid();
        person.install("/zae-tunnel").unwrap();
        person.calls();

        let removed = person.launchd.uninstall().unwrap();

        assert_eq!(
            removed.unwrap(),
            [
                format!("removed: {}", person.plist().display()),
                format!("removed: {}", person.log().display()),
            ]
        );
        assert!(!person.plist().exists());
        assert!(!person.log().parent().unwrap().exists());
        assert!(!person.file("loaded").exists());
        let print = format!("print gui/{uid}/com.zeroae.zae-tunnel");
        assert_eq!(
            person.calls(),
            [
                print.clone(),
                format!("bootout gui/{uid}/com.zeroae.zae-tunnel"),
                print.clone(),
            ]
        );

        assert!(person.launchd.uninstall().unwrap().is_none());
        assert_eq!(person.calls(), [print]);
    }

    /// The file of one that runs may be gone.
    #[test]
    fn an_agent_without_its_file_is_stopped() {
        let person = Person::new();
        person.install("/zae-tunnel").unwrap();
        fs::remove_file(person.plist()).unwrap();
        assert!(person.launchd.uninstall().unwrap().is_some());
        assert!(!person.file("loaded").exists());
    }

    #[test]
    fn an_agent_that_does_not_stop_is_said_and_stays_installed() {
        let person = Person::new();
        person.install("/zae-tunnel").unwrap();
        fs::write(person.file("refuse-bootout"), "Boot-out failed: 150\n").unwrap();
        let refused = person.launchd.uninstall().err();
        assert_eq!(refused.unwrap(), "launchctl: Boot-out failed: 150");
        assert!(person.plist().exists());
    }

    #[test]
    fn a_file_of_somebody_elses_making_is_left_alone() {
        let person = Person::new();
        fs::create_dir_all(person.plist().parent().unwrap()).unwrap();
        fs::write(person.plist(), "theirs").unwrap();
        for refused in [
            person.install("/zae-tunnel").err(),
            person.launchd.uninstall().err(),
        ] {
            assert!(refused.unwrap().contains("did not make this file"));
        }
        assert_eq!(fs::read_to_string(person.plist()).unwrap(), "theirs");
        assert_eq!(person.calls(), [""; 0]);
    }
}
