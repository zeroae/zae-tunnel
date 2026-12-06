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

const LABEL: &str = "com.zeroae.zae-tunnel-agent";
/// The label in releases before the agent's command was `agent run`.
const OLD: &str = "com.zeroae.zae-tunnel";
/// What made a job of that label, before and after `service install` was `agent install`.
const MADE_THEN: [&str; 2] = [MADE, "Made by `zae-tunnel service install`"];

/// An agent of the old label, which [`replace`] stopped and removed.
pub struct Earlier {
    plist: PathBuf,
}

/// Stops and removes the agent that an earlier release installed under the old label.
pub fn replace() -> Result<Option<Earlier>, String> {
    Launchd::of_this_person()?.replace()
}

pub fn install(agent: &Agent, earlier: Option<&Earlier>) -> Result<Installed, String> {
    Launchd::of_this_person()?.install(agent, earlier)
}

pub fn uninstall() -> Result<Option<Vec<String>>, String> {
    Launchd::of_this_person()?.uninstall()
}

/// The agent's LaunchAgent, where `install` made it.
pub fn installed() -> Result<Option<String>, String> {
    Launchd::of_this_person()?.installed()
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

    fn replace(&self) -> Result<Option<Earlier>, String> {
        let plist = self.plist_of(OLD);
        // One that cannot be read is nobody's that we know of.
        let text = fs::read_to_string(&plist).unwrap_or_default();
        if !MADE_THEN.iter().any(|made| text.contains(made)) {
            return Ok(None);
        }
        if self.loaded(OLD).is_some() {
            self.stop(OLD)?;
        }
        remove(&plist)?;
        Ok(Some(Earlier { plist }))
    }

    fn install(&self, agent: &Agent, earlier: Option<&Earlier>) -> Result<Installed, String> {
        let (plist, log) = (self.plist(), self.log());
        let text = job(agent, &log)?;
        let before = made(&plist)?;
        let loaded = self.loaded(LABEL);
        let runs = loaded == Some(Loaded::Running);
        self.enable()?;
        let started = if loaded.is_some() && before.as_ref() == Some(&text) {
            private(&log).map_err(failed(&log)).and_then(|()| {
                if !runs {
                    self.launchctl(&["kickstart", &target(LABEL)])?;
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
        let replaced = earlier.map(|it| {
            let plist = shown(&it.plist);
            format!("replaced: {plist}, the agent's LaunchAgent before it was renamed")
        });
        let set = [
            format!("LaunchAgent: {}", shown(&plist)),
            format!("logs: {}", shown(&log)),
        ];
        Ok(Installed {
            state: match (started, runs) {
                (false, _) => State::AtLogin,
                (true, false) => State::Started,
                (true, true) => State::Running,
            },
            set: replaced.into_iter().chain(set).collect(),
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
            self.launchctl(&["enable", &target(LABEL)])?;
        }
        Ok(())
    }

    /// Has launchd start this job, in place of one that is loaded. `false` where it is
    /// to start only when the person logs in at the screen.
    fn load(&self, loaded: bool, plist: &Path, text: &str, log: &Path) -> Result<bool, String> {
        if loaded {
            self.stop(LABEL)?;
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

    fn installed(&self) -> Result<Option<String>, String> {
        let plist = self.plist();
        Ok(made(&plist)?.map(|_| format!("LaunchAgent: {}", shown(&plist))))
    }

    fn uninstall(&self) -> Result<Option<Vec<String>>, String> {
        let file = made(&self.plist())?;
        let earlier = self.replace()?;
        let loaded = self.loaded(LABEL);
        let ours = file.is_some() || loaded.is_some();
        if !ours && earlier.is_none() {
            return Ok(None);
        }
        if loaded.is_some() {
            self.stop(LABEL)?;
        }
        self.remove()?;
        let old = earlier.map(|it| format!("removed: {}", shown(&it.plist)));
        let plist = ours.then(|| format!("removed: {}", shown(&self.plist())));
        let log = format!("removed: {}", shown(&self.log()));
        Ok(Some(old.into_iter().chain(plist).chain([log]).collect()))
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

    /// Whether launchd has the agent of a label.
    fn loaded(&self, label: &str) -> Option<Loaded> {
        let said = self.launchctl(&["print", &target(label)]).ok()?;
        let runs = said.lines().any(|line| line.trim() == "state = running");
        Some(if runs { Loaded::Running } else { Loaded::Not })
    }

    /// Has launchd stop the agent of a label and forget it, which takes as long as the
    /// agent does.
    fn stop(&self, label: &str) -> Result<(), String> {
        let asked = self.launchctl(&["bootout", &target(label)]);
        let until = Instant::now() + self.patience;
        while self.loaded(label).is_some() {
            if Instant::now() >= until {
                asked?;
                return Err("launchd does not stop the agent".into());
            }
            thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    }

    fn plist(&self) -> PathBuf {
        self.plist_of(LABEL)
    }

    fn plist_of(&self, label: &str) -> PathBuf {
        let folder = self.home.join("Library/LaunchAgents");
        folder.join(format!("{label}.plist"))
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

/// The agent of a label in it.
fn target(label: &str) -> String {
    format!("{}/{label}", screen())
}

fn job(agent: &Agent, log: &Path) -> Result<String, String> {
    let program = escaped(&agent.program)?;
    let folder = escaped(&agent.folder)?;
    let log = escaped(log)?;
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- {MADE}. To undo it: zae-tunnel agent uninstall -->
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{program}</string>
    <string>agent</string>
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
    /// is loaded: `loaded` for the agent, and `old-loaded` for the agent of its old
    /// label. A file `refuse-<verb>` makes it refuse.
    const TOOL: &str = r#"#!/bin/sh
cd "${0%/*}" || exit 9
echo "$*" >> calls
if [ -e "refuse-$1" ]; then read -r reason < "refuse-$1"; echo "$reason" >&2; exit 5; fi
loaded=loaded
for word in "$2" "$3"; do
  case "$word" in */com.zeroae.zae-tunnel|*/com.zeroae.zae-tunnel.plist) loaded=old-loaded ;; esac
done
case "$1 $2" in
  "print "*/com.zeroae.zae-tunnel-agent|"print "*/com.zeroae.zae-tunnel)
    [ -e $loaded ] || exit 113
    if [ -e stopped ]; then echo "state = not running"; else echo "	state = running"; fi ;;
  "print "*) [ ! -e no-screen ] ;;
  "bootstrap "*)
    if [ -e no-screen ]; then echo "Bootstrap failed: 125" >&2; exit 125; fi
    if [ -e $loaded ]; then echo "Bootstrap failed: 5" >&2; exit 5; fi
    : > $loaded ;;
  "bootout "*) /bin/rm -f $loaded ;;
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

        /// Installs as `agent install` does, in place of an agent of the old label.
        fn install(&self, program: &str) -> Result<Installed, String> {
            let earlier = self.launchd.replace()?;
            let agent = Agent {
                program: program.into(),
                folder: "/Users/me/Library/Application Support/zae-tunnel".into(),
            };
            self.launchd.install(&agent, earlier.as_ref())
        }

        /// The job as releases before `agent run` made it, under the label it had then,
        /// loaded.
        fn old(&self, made_by: &str) -> PathBuf {
            let old = self.plist().with_file_name("com.zeroae.zae-tunnel.plist");
            fs::create_dir_all(old.parent().unwrap()).unwrap();
            let text = format!("<!-- Made by `zae-tunnel {made_by}`. -->\n<plist/>\n");
            fs::write(&old, text).unwrap();
            fs::write(self.file("old-loaded"), "").unwrap();
            old
        }

        fn plist(&self) -> PathBuf {
            let folder = self.home.path().join("Library/LaunchAgents");
            folder.join("com.zeroae.zae-tunnel-agent.plist")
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
                format!("print gui/{uid}/com.zeroae.zae-tunnel-agent"),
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
<!-- Made by `zae-tunnel agent install`. To undo it: zae-tunnel agent uninstall -->
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>com.zeroae.zae-tunnel-agent</string>
  <key>ProgramArguments</key>
  <array>
    <string>/Users/me/a b/zae-tunnel</string>
    <string>agent</string>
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
        let print = format!("print gui/{uid}/com.zeroae.zae-tunnel-agent");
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
                format!("kickstart gui/{uid}/com.zeroae.zae-tunnel-agent"),
            ]
        );

        let moved = person.install("/moved/zae-tunnel").unwrap();
        assert!(moved.state == State::Running);
        assert_eq!(
            person.calls(),
            [
                print.clone(),
                disabled,
                format!("bootout gui/{uid}/com.zeroae.zae-tunnel-agent"),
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
        let enable = format!("enable gui/{uid}/com.zeroae.zae-tunnel-agent");
        for (line, off) in [
            ("\"com.zeroae.zae-tunnel-agent\" => disabled", true),
            // As older releases say it.
            ("\"com.zeroae.zae-tunnel-agent\" => true", true),
            ("\"com.zeroae.zae-tunnel-agent\" => enabled", false),
            ("\"com.zeroae.zae-tunnel-agent\" => false", false),
            ("\"com.zeroae.zae-tunnel-agent.other\" => disabled", false),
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
    fn the_agent_is_installed_while_its_launch_agent_is_there() {
        let person = Person::new();
        assert_eq!(person.launchd.installed(), Ok(None));
        person.install("/zae-tunnel").unwrap();
        person.calls();

        let installed = person.launchd.installed();

        let plist = person.plist().display().to_string();
        assert_eq!(installed, Ok(Some(format!("LaunchAgent: {plist}"))));
        // It changes nothing of launchd's.
        assert_eq!(person.calls(), Vec::<String>::new());
        person.launchd.uninstall().unwrap();
        assert_eq!(person.launchd.installed(), Ok(None));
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
        let print = format!("print gui/{uid}/com.zeroae.zae-tunnel-agent");
        assert_eq!(
            person.calls(),
            [
                print.clone(),
                format!("bootout gui/{uid}/com.zeroae.zae-tunnel-agent"),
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
    fn an_install_replaces_the_agent_of_the_old_label_and_leaves_one() {
        for made_by in ["agent install", "service install"] {
            let person = Person::new();
            let uid = person.uid();
            let old = person.old(made_by);

            let installed = person.install("/zae-tunnel").unwrap();

            assert!(installed.state == State::Started);
            assert_eq!(
                installed.set[0],
                format!(
                    "replaced: {}, the agent's LaunchAgent before it was renamed",
                    old.display()
                )
            );
            assert!(!old.exists(), "{made_by}");
            assert!(!person.file("old-loaded").exists(), "{made_by}");
            assert!(person.file("loaded").exists(), "{made_by}");
            let asked = person.calls();
            let bootout = format!("bootout gui/{uid}/com.zeroae.zae-tunnel");
            assert!(asked.contains(&bootout), "{asked:?}");
            let jobs = fs::read_dir(old.parent().unwrap()).unwrap();
            let jobs: Vec<_> = jobs.map(|it| it.unwrap().file_name()).collect();
            assert_eq!(jobs, ["com.zeroae.zae-tunnel-agent.plist"], "{made_by}");
        }

        // Nor is one of somebody else's making touched.
        let person = Person::new();
        let theirs = person.plist().with_file_name("com.zeroae.zae-tunnel.plist");
        fs::create_dir_all(theirs.parent().unwrap()).unwrap();
        fs::write(&theirs, "theirs").unwrap();
        let installed = person.install("/zae-tunnel").unwrap();
        assert!(installed.set[0].starts_with("LaunchAgent: "));
        assert_eq!(fs::read_to_string(&theirs).unwrap(), "theirs");
    }

    #[test]
    fn the_removal_removes_the_agent_of_the_old_label_too() {
        let person = Person::new();
        let old = person.old("agent install");

        let removed = person.launchd.uninstall().unwrap();

        assert_eq!(
            removed.unwrap(),
            [
                format!("removed: {}", old.display()),
                format!("removed: {}", person.log().display()),
            ]
        );
        assert!(!old.exists());
        assert!(!person.file("old-loaded").exists());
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
