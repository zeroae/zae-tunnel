//! The start at login for real: this installs the agent for whoever runs it, and removes
//! it. So it runs only where it is asked for and `ZAE_TUNNEL_TEST_INSTALL` is 1, as on a
//! runner of `.github/workflows/checks.yml`.

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use tempfile::TempDir;
use zae_tunnel_agent::Lock;

/// How long a system may take to start the agent, or to see it gone.
const PATIENCE: Duration = Duration::from_secs(60);

/// The program in a folder of a name that each system's format has to escape, and the
/// folder it keeps tunnels in. Nothing stays installed once it is dropped.
struct Person {
    _place: TempDir,
    program: PathBuf,
    folder: PathBuf,
}

impl Person {
    fn new(name: &str) -> Person {
        let place = tempfile::tempdir().unwrap();
        let folder = place.path().join(name);
        fs::create_dir(&folder).unwrap();
        let built = Path::new(env!("CARGO_BIN_EXE_zae-tunnel"));
        let program = folder.join(built.file_name().unwrap());
        fs::copy(built, &program).unwrap();
        let folder = folder.join("kept");
        Person {
            _place: place,
            program,
            folder,
        }
    }

    fn run(&self, arguments: &[&str]) -> Output {
        Command::new(&self.program)
            .args(arguments)
            .env("ZAE_TUNNEL_CONFIG_DIR", &self.folder)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    fn agent(&self, verb: &str) -> String {
        let output = self.run(&["agent", verb]);
        assert!(output.status.success(), "{verb}: {output:?}");
        let said = String::from_utf8(output.stdout).unwrap();
        println!("{said}");
        said
    }

    /// Whether an agent has the lock on the folder.
    fn locked(&self) -> bool {
        matches!(Lock::take(&self.folder.join("agent.lock")), Ok(None))
    }
}

impl Drop for Person {
    fn drop(&mut self) {
        self.run(&["agent", "uninstall"]);
    }
}

fn until<T>(what: &str, look: impl Fn() -> Option<T>) -> T {
    let begun = Instant::now();
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(begun.elapsed() < PATIENCE, "{what}");
        thread::sleep(Duration::from_millis(200));
    }
}

fn printed(tool: &str, arguments: &[&str]) -> Option<String> {
    let output = Command::new(tool).args(arguments).output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    output.status.success().then_some(text)
}

#[ignore = "it installs the agent for whoever runs it"]
#[test]
fn the_system_starts_the_agent_and_removes_it() {
    let allowed = env::var("ZAE_TUNNEL_TEST_INSTALL");
    assert_eq!(
        allowed.as_deref(),
        Ok("1"),
        "this test installs the agent for whoever runs it"
    );
    assert!(!system::installed(), "an agent is installed here already");
    let before = system::before();
    let person = Person::new(system::name(before));

    let said = person.agent("install");
    assert!(said.starts_with("The agent runs now,"), "{said}");
    let first = until("the system starts the agent", system::agent);
    system::assert_runs(first, &person.program);
    until("the agent has its lock", || person.locked().then_some(()));
    let other = person.run(&["agent", "run"]);
    let refused = String::from_utf8(other.stderr).unwrap();
    assert!(refused.starts_with("an agent runs already"), "{refused}");
    system::assert_installed(before, &said);
    let status = person.agent("status");
    let runs = "The agent of this machine runs.\nIt is installed, and starts when you log in.\n";
    assert!(status.starts_with(runs), "{status}");

    system::turn_off();
    person.agent("install");
    assert_eq!(system::agent(), Some(first), "it goes on");
    assert!(!system::is_off());

    // As after a crash, or after a logout on Windows.
    system::kill(first);
    until("the first is gone", || {
        (system::agent() != Some(first)).then_some(())
    });
    system::log_in();
    let second = until("the system starts the agent again", system::agent);
    assert_ne!(second, first);
    system::assert_runs(second, &person.program);
    until("the second has its lock", || person.locked().then_some(()));

    let said = person.agent("uninstall");
    assert!(said.starts_with("The agent is stopped,"), "{said}");
    until("the agent is gone", || {
        system::agent().is_none().then_some(())
    });
    assert!(!person.locked());
    assert!(!system::installed());
    system::assert_as_before(before);
    let status = person.agent("status");
    let stopped = "The agent of this machine does not run. To run it: zae-tunnel agent run\n\
                   It is not installed,";
    assert!(status.starts_with(stopped), "{status}");

    let said = person.agent("uninstall");
    assert!(said.starts_with("Nothing is installed"), "{said}");

    if !system::stays_installable(before) {
        println!("not run: the removal of an agent whose file is gone");
        return;
    }
    person.agent("install");
    until("the system starts the agent", system::agent);
    system::lose_the_file();
    let said = person.agent("uninstall");
    assert!(said.starts_with("The agent is stopped,"), "{said}");
    until("the agent is gone", || {
        system::agent().is_none().then_some(())
    });
    assert!(!system::installed());
    system::assert_as_before(before);
}

#[cfg(target_os = "linux")]
mod system {
    use super::*;

    const UNIT: &str = "zae-tunnel-agent.service";

    fn unit() -> PathBuf {
        let folder = dirs::config_dir().unwrap().join("systemd/user");
        folder.join(UNIT)
    }

    /// `None` without a manager, which ends with the lingering of a person who is not
    /// logged in.
    fn property(name: &str) -> Option<String> {
        let property = format!("--property={name}");
        let shown = printed("systemctl", &["--user", "show", UNIT, &property, "--value"]);
        shown.map(|shown| shown.trim().to_owned())
    }

    fn uid() -> String {
        rustix::process::getuid().to_string()
    }

    fn lingers() -> bool {
        let uid = uid();
        let shown = printed("loginctl", &["show-user", &uid, "--property=Linger"]);
        shown.is_some_and(|shown| shown.trim() == "Linger=yes")
    }

    /// Whether the person lingers.
    pub fn before() -> bool {
        lingers()
    }

    /// The two ways to write a program's path.
    pub fn name(lingers: bool) -> &'static str {
        if lingers {
            "a 'b' \"c\" %n&é$x\\y"
        } else {
            "a b%n&é$x"
        }
    }

    /// Where the person did not linger, the uninstall turned lingering off again, and
    /// with it ends the manager of one who is not logged in: nothing is installed then.
    pub fn stays_installable(lingered: bool) -> bool {
        lingered
    }

    pub fn installed() -> bool {
        let wanted = unit().with_file_name("default.target.wants").join(UNIT);
        let loaded = property("LoadState").is_some_and(|state| state != "not-found");
        unit().exists() || wanted.is_symlink() || loaded
    }

    pub fn agent() -> Option<u32> {
        let id = property("MainPID")?.parse().unwrap();
        (id != 0 && property("ActiveState")? == "active").then_some(id)
    }

    pub fn assert_runs(agent: u32, program: &Path) {
        until("the agent is this program", || {
            let runs = fs::read_link(format!("/proc/{agent}/exe")).ok()?;
            (runs == program).then_some(())
        });
    }

    pub fn assert_installed(lingered: bool, said: &str) {
        assert_eq!(property("UnitFileState").as_deref(), Some("enabled"));
        let says = if lingered {
            "  lingering: on already,"
        } else if lingers() {
            "  lingering: turned on,"
        } else {
            "  lingering: off, so the agent stops when you log out."
        };
        assert!(said.contains(says), "{says:?} is not in {said}");
    }

    pub fn kill(agent: u32) {
        printed("kill", &["-KILL", &agent.to_string()]).unwrap();
    }

    /// systemd itself starts it again.
    pub fn log_in() {}

    pub fn assert_as_before(lingered: bool) {
        assert_eq!(lingers(), lingered);
    }

    /// Has it start no more when the person logs in.
    pub fn turn_off() {
        printed("systemctl", &["--user", "disable", "--quiet", UNIT]).unwrap();
        assert!(is_off());
    }

    pub fn is_off() -> bool {
        property("UnitFileState").as_deref() == Some("disabled")
    }

    pub fn lose_the_file() {
        fs::remove_file(unit()).unwrap();
    }
}

#[cfg(target_os = "macos")]
mod system {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    const LABEL: &str = "com.zeroae.zae-tunnel-agent";

    fn library() -> PathBuf {
        dirs::home_dir().unwrap().join("Library")
    }

    fn log() -> PathBuf {
        library().join("Logs/zae-tunnel/agent.log")
    }

    fn job() -> Option<String> {
        let uid = rustix::process::getuid().as_raw();
        printed("launchctl", &["print", &format!("gui/{uid}/{LABEL}")])
    }

    /// Nothing that is put back.
    pub fn before() -> bool {
        false
    }

    pub fn name(_: bool) -> &'static str {
        "a 'b' \"c\" %n&é<$x>\\y"
    }

    pub fn stays_installable(_: bool) -> bool {
        true
    }

    pub fn installed() -> bool {
        let plist = library().join(format!("LaunchAgents/{LABEL}.plist"));
        job().is_some() || plist.exists() || log().parent().unwrap().exists()
    }

    pub fn agent() -> Option<u32> {
        let job = job()?;
        let id = job
            .lines()
            .find_map(|line| line.trim().strip_prefix("pid = "));
        id.map(|id| id.parse().unwrap())
    }

    pub fn assert_runs(agent: u32, program: &Path) {
        assert!(program.exists());
        until("the agent is the program", || {
            let runs = printed("ps", &["-ww", "-o", "command=", "-p", &agent.to_string()])?;
            runs.trim_end()
                .ends_with("/zae-tunnel agent run")
                .then_some(())
        });
    }

    pub fn assert_installed(_: bool, said: &str) {
        println!("{:?}", job());
        assert!(
            said.contains(&format!("logs: {}", log().display())),
            "{said}"
        );
        let mode = fs::metadata(log()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        until("the agent logs", || {
            let logged = fs::read_to_string(log()).unwrap();
            logged.contains("Running the tunnels").then_some(())
        });
    }

    pub fn kill(agent: u32) {
        printed("kill", &["-KILL", &agent.to_string()]).unwrap();
    }

    /// launchd itself starts it again.
    pub fn log_in() {}

    pub fn assert_as_before(_: bool) {}

    fn target() -> String {
        let uid = rustix::process::getuid().as_raw();
        format!("gui/{uid}/{LABEL}")
    }

    /// Has it start no more when the person logs in.
    pub fn turn_off() {
        printed("launchctl", &["disable", &target()]).unwrap();
        assert!(is_off());
    }

    pub fn is_off() -> bool {
        let uid = rustix::process::getuid().as_raw();
        let said = printed("launchctl", &["print-disabled", &format!("gui/{uid}")]).unwrap();
        println!("{said}");
        let mut lines = said.lines().map(str::trim);
        lines.any(|line| {
            line.strip_prefix(&format!("\"{LABEL}\" => "))
                .is_some_and(|said| matches!(said, "disabled" | "true"))
        })
    }

    pub fn lose_the_file() {
        fs::remove_file(library().join(format!("LaunchAgents/{LABEL}.plist"))).unwrap();
    }
}

#[cfg(windows)]
mod system {
    use std::os::windows::process::CommandExt;

    use super::*;

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const APPROVED: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

    fn value() -> Option<String> {
        let key = windows_registry::CURRENT_USER.open(RUN).ok()?;
        key.get_string("zae-tunnel").ok()
    }

    fn kept() -> PathBuf {
        let local = dirs::data_local_dir().unwrap();
        local.join("zae-tunnel").join("agent")
    }

    /// Nothing that is put back.
    pub fn before() -> bool {
        false
    }

    pub fn name(_: bool) -> &'static str {
        "a 'b' %n&é"
    }

    pub fn stays_installable(_: bool) -> bool {
        true
    }

    pub fn installed() -> bool {
        value().is_some() || kept().exists()
    }

    /// The process that is the agent without a window, wherever it is from.
    pub fn agent() -> Option<u32> {
        let script = "$ErrorActionPreference = 'Stop'; \
            Get-CimInstance Win32_Process -Filter \"Name='zae-tunnel.exe'\" | \
            Where-Object { $_.CommandLine -like '* agent agent' } | \
            ForEach-Object { $_.ProcessId }";
        let arguments = ["-NoProfile", "-NonInteractive", "-Command", script];
        let found = printed("powershell.exe", &arguments).expect("PowerShell runs");
        let ids: Vec<_> = found.split_whitespace().collect();
        assert!(ids.len() < 2, "{ids:?}");
        ids.first().map(|id| id.parse().unwrap())
    }

    pub fn assert_runs(_: u32, program: &Path) {
        let program = program.to_str().unwrap();
        assert_eq!(value(), Some(format!("\"{program}\" agent start")));
    }

    pub fn assert_installed(_: bool, said: &str) {
        let log = kept().join("agent.log");
        assert!(said.contains(&log.display().to_string()), "{said}");
        until("the agent logs", || {
            let logged = fs::read_to_string(&log).unwrap();
            logged.contains("Running the tunnels").then_some(())
        });
    }

    pub fn kill(agent: u32) {
        printed("taskkill", &["/F", "/PID", &agent.to_string()]).unwrap();
    }

    /// Windows runs what the Run key holds when somebody logs in, and only then. So
    /// this runs it, as a command line whole.
    pub fn log_in() {
        let command = value().unwrap();
        let started = Command::new("cmd.exe")
            .raw_arg(format!("/d /s /c \"{command}\""))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(started.success(), "{command}: {started}");
    }

    pub fn assert_as_before(_: bool) {}

    /// Has it start no more when the person logs in, as Task Manager does.
    pub fn turn_off() {
        let key = windows_registry::CURRENT_USER.create(APPROVED).unwrap();
        let off = [3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        key.set_bytes("zae-tunnel", windows_registry::Type::Bytes, &off)
            .unwrap();
        assert!(is_off());
    }

    pub fn is_off() -> bool {
        let key = windows_registry::CURRENT_USER.open(APPROVED);
        key.is_ok_and(|key| key.get_value("zae-tunnel").is_ok())
    }

    /// The value of the Run key, which is what it has for a file.
    pub fn lose_the_file() {
        let mut options = windows_registry::CURRENT_USER.options();
        let key = options.read().write().open(RUN).unwrap();
        key.remove_value("zae-tunnel").unwrap();
    }
}
