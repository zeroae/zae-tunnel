//! The program as the agent on a box, run as a process of its own against the agent
//! crate's stand-in for AWS's services.

#[path = "../../zae-tunnel-agent/tests/replay/mod.rs"]
mod replay;

use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use replay::{Aws, code};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdout, Command},
    time::timeout,
};

const TUNNEL: &str = "5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11";

/// The program with nothing of this process's environment, so with no AWS credentials
/// and no sign-in to find.
fn program(aws: &Aws, home: &Path, arguments: &[&str]) -> Command {
    let mut program = Command::new(env!("CARGO_BIN_EXE_zae-tunnel"));
    program
        .args(arguments)
        .env_clear()
        .env("ZAE_TUNNEL_CONFIG_DIR", home)
        .env("ZAE_TUNNEL_ENDPOINT", &aws.url)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // Windows opens no socket without it.
    if let Some(root) = std::env::var_os("SystemRoot") {
        program.env("SystemRoot", root);
    }
    program
}

/// What a run printed, and whether it succeeded.
#[derive(Debug)]
struct Run {
    succeeded: bool,
    stdout: String,
    stderr: String,
}

/// Runs a program with a text on its standard input.
async fn with_input(mut program: Command, input: &str) -> Run {
    let run = async {
        let mut program = program.spawn().unwrap();
        let mut stdin = program.stdin.take().unwrap();
        // One that does not read it may be gone.
        let _ = stdin.write_all(input.as_bytes()).await;
        drop(stdin);
        program.wait_with_output().await.unwrap()
    };
    let output = timeout(Duration::from_secs(30), run).await;
    let output = output.expect("the program does not end");
    Run {
        succeeded: output.status.success(),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

async fn register(aws: &Aws, home: &Path, tunnel: &str, name: &str) -> Run {
    let input = format!("{}\n", code(tunnel, name).secret());
    with_input(program(aws, home, &["register"]), &input).await
}

/// An agent that runs.
struct Agent {
    program: Child,
    printed: Lines<BufReader<ChildStdout>>,
}

impl Agent {
    fn start(aws: &Aws, home: &Path) -> Agent {
        let mut program = program(aws, home, &["run"]).spawn().unwrap();
        let printed = BufReader::new(program.stdout.take().unwrap()).lines();
        Agent { program, printed }
    }

    /// Waits for a line, and gives the ones before it too.
    async fn until(&mut self, line: &str) -> Vec<String> {
        let mut lines = Vec::new();
        let found = timeout(Duration::from_secs(20), async {
            while lines.last().is_none_or(|last| last != line) {
                let next = self.printed.next_line().await.unwrap();
                lines.push(next.unwrap_or_else(|| panic!("no more lines")));
            }
        });
        assert!(found.await.is_ok(), "no {line:?} in {lines:?}");
        lines
    }
}

#[tokio::test]
async fn a_pasted_code_registers_a_tunnel_with_no_sign_in() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();

    let run = register(&aws, home.path(), TUNNEL, "home").await;

    assert!(run.succeeded, "{run:?}");
    assert_eq!(
        run.stdout,
        "Registered home.\nTo bring it online: zae-tunnel run\n"
    );
    assert_eq!(run.stderr, "");
    aws.assert_as_recorded();
    assert!(home.path().join("tunnels").join(TUNNEL).exists());
    let printed = [run.stdout, run.stderr].concat();
    for secret in &aws.state().secrets {
        assert!(!printed.contains(secret), "{secret} is in {printed}");
    }
}

#[tokio::test]
async fn a_code_that_was_used_says_so_and_what_to_do() {
    let aws = Aws::replay(&["register", "code-used"]).await;
    let home = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let first = register(&aws, home.path(), TUNNEL, "home").await;
    assert!(first.succeeded, "{first:?}");

    // The same code on another box.
    let again = register(&aws, other.path(), TUNNEL, "home").await;

    assert!(!again.succeeded);
    assert_eq!(again.stdout, "");
    assert_eq!(
        again.stderr,
        "the registration code is used: it registers one tunnel, once\n\
         To get another, where you are signed in: \
         zae-tunnel registration-code https://broker.example home\n"
    );
    // And on this one, where nothing is asked.
    let asked = aws.state().asked.len();
    let here = register(&aws, home.path(), TUNNEL, "home").await;
    assert!(!here.succeeded);
    assert_eq!(
        here.stderr,
        "the tunnel of this registration code is registered on this box\n"
    );
    assert_eq!(aws.state().asked.len(), asked);
}

#[tokio::test]
async fn a_code_is_no_argument_and_a_text_that_is_no_code_is_not_repeated() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let code = code(TUNNEL, "home").secret();

    let run = with_input(program(&aws, home.path(), &["register", &code]), "").await;
    assert!(!run.succeeded);
    assert!(run.stderr.contains("is no argument"), "{run:?}");
    assert!(!run.stderr.contains(&code), "{run:?}");

    for wrong in ["", "\n", &code[..code.len() - 9]] {
        let run = with_input(program(&aws, home.path(), &["register"]), wrong).await;
        assert!(!run.succeeded);
        assert_eq!(
            run.stderr,
            "this is not a registration code of this release of zae-tunnel\n"
        );
    }
    assert_eq!(aws.state().asked.len(), 0);
}

#[tokio::test]
async fn one_agent_runs_every_tunnel_until_it_is_stopped() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let home = tempfile::tempdir().unwrap();
    register(&aws, home.path(), "id-of-first", "first").await;
    let mut agent = Agent::start(&aws, home.path());
    agent.until("first: online").await;

    let second = register(&aws, home.path(), "id-of-second", "second").await;
    assert_eq!(
        second.stdout,
        "Registered second.\nThe agent that runs on this box brings it online.\n"
    );
    agent.until("second: online").await;
    aws.until("both are online", |state| state.online.len() == 2)
        .await;

    // There is no second process.
    let other = with_input(program(&aws, home.path(), &["run"]), "").await;
    assert!(!other.succeeded);
    assert!(
        other.stderr.starts_with("an agent runs already"),
        "{other:?}"
    );
    assert_eq!(aws.state().online.len(), 2);

    #[cfg(unix)]
    {
        let id = agent.program.id().unwrap().to_string();
        let stopped = Command::new("kill").arg(&id).status().await.unwrap();
        assert!(stopped.success());
        agent.until("Stopped.").await;
        let ended = agent.program.wait().await.unwrap();
        assert!(ended.success(), "{ended}");
        aws.until("each says so", |state| state.goodbyes == 2).await;
    }
    #[cfg(not(unix))]
    agent.program.kill().await.unwrap();
    aws.until("both are offline", |state| state.online.is_empty())
        .await;
    aws.assert_as_recorded();
}

#[tokio::test]
async fn an_agent_that_is_too_old_says_that_a_newer_version_is_needed_and_runs_on() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    aws.accept_from("99.0.0");
    let home = tempfile::tempdir().unwrap();
    register(&aws, home.path(), TUNNEL, "home").await;
    let mut agent = Agent::start(&aws, home.path());

    let own = env!("CARGO_PKG_VERSION");
    let line = format!(
        "home: a newer zae-tunnel is needed: this one is {own}, and its broker accepts 99.0.0 \
         or newer"
    );
    let first = agent.until(&line).await;
    // It runs on, and takes up another tunnel.
    register(&aws, home.path(), "id-of-second", "second").await;
    let rest = agent.until("second: online").await;
    agent.program.kill().await.unwrap();

    let told = [first, rest].concat();
    assert_eq!(told.iter().filter(|it| **it == line).count(), 1);
    aws.assert_as_recorded();
}

#[tokio::test]
async fn a_session_is_closed_and_a_recording_holds_no_secret() {
    let aws = Aws::replay(&["register", "session", "report"]).await;
    let home = tempfile::tempdir().unwrap();
    register(&aws, home.path(), TUNNEL, "home").await;
    let file = home.path().join("recording.jsonl");
    let mut command = program(&aws, home.path(), &["run"]);
    command.env("ZAE_TUNNEL_RECORD", &file);
    let mut program = command.spawn().unwrap();
    let printed = BufReader::new(program.stdout.take().unwrap()).lines();
    let mut agent = Agent { program, printed };

    let line = "home: closed a session of type Standard_Stream";
    let printed = agent.until(line).await.join("\n");
    agent.program.kill().await.unwrap();

    aws.assert_as_recorded();
    let recorded = fs::read_to_string(&file).unwrap();
    assert!(recorded.contains("Terminating"), "{recorded}");
    for secret in &aws.state().secrets {
        assert!(!printed.contains(secret), "{secret} is in {printed}");
        assert!(!recorded.contains(secret), "{secret} is in {recorded}");
    }
}

#[tokio::test]
async fn what_stands_in_for_aws_is_on_this_machine() {
    let aws = Aws::replay(&[]).await;
    let home = tempfile::tempdir().unwrap();
    for elsewhere in [
        "http://203.0.113.7",
        "http://localhost",
        "https://127.0.0.1",
        "http://127.0.0.1@203.0.113.7",
        "127.0.0.1:80",
    ] {
        let mut program = program(&aws, home.path(), &["run"]);
        program.env("ZAE_TUNNEL_ENDPOINT", elsewhere);
        let run = with_input(program, "").await;
        assert!(!run.succeeded, "{elsewhere}");
        assert_eq!(
            run.stderr,
            "ZAE_TUNNEL_ENDPOINT is no address of this machine\n"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn what_proves_the_box_is_in_the_users_own_configuration_folder_and_theirs_alone() {
    use std::os::unix::fs::PermissionsExt;

    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let mut program = program(&aws, home.path(), &["register"]);
    program
        .env_remove("ZAE_TUNNEL_CONFIG_DIR")
        .env("HOME", home.path());
    let run = with_input(program, &code(TUNNEL, "home").secret()).await;
    assert!(run.succeeded, "{run:?}");

    let folder = home.path().join(if cfg!(target_os = "macos") {
        "Library/Application Support/zae-tunnel"
    } else {
        ".config/zae-tunnel"
    });
    let found = under(&folder.join("tunnels"));
    assert_eq!(found.len(), 2, "{found:?}");
    for path in &found {
        let mode = fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let expected = if path.is_dir() { 0o700 } else { 0o600 };
        assert_eq!(mode, expected, "{path:?}");
    }
    for folder in [&folder, &folder.join("tunnels")] {
        let mode = fs::metadata(folder).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "{folder:?}");
    }
}

/// No variable moves the local profile folder, so this is the real one.
#[cfg(windows)]
#[tokio::test]
async fn what_proves_the_box_is_in_the_local_profile_folder_and_its_users_alone() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    // A tunnel of its own, whatever else is registered here.
    let tunnel = format!("test-{}", std::process::id());
    let mut program = program(&aws, home.path(), &["register"]);
    program.env_remove("ZAE_TUNNEL_CONFIG_DIR");
    let run = with_input(program, &code(&tunnel, "home").secret()).await;
    let local = std::env::var_os("LOCALAPPDATA").expect("there is a local profile folder");
    let folder = Path::new(&local)
        .join("zae-tunnel")
        .join("tunnels")
        .join(tunnel);
    let found = under(&folder);

    let script = "$ErrorActionPreference = 'Stop'; \
        'me ' + [Security.Principal.WindowsIdentity]::GetCurrent().User.Value; \
        (Get-Acl -LiteralPath $env:ZAE_TEST_FILE).GetAccessRules($true, $true, \
        [Security.Principal.SecurityIdentifier]) | ForEach-Object { \
        \"$($_.AccessControlType) $($_.IdentityReference.Value)\" }";
    let mut rules = Vec::new();
    for path in found.iter().filter(|path| path.is_file()) {
        let output = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .env("ZAE_TEST_FILE", path)
            .output()
            .await
            .unwrap();
        rules.push((output.status, String::from_utf8(output.stdout).unwrap()));
    }
    fs::remove_dir_all(&folder).unwrap();

    assert!(run.succeeded, "{run:?}");
    let [(status, printed)] = &rules[..] else {
        panic!("{rules:?}");
    };
    assert!(status.success(), "{printed}");
    let mut lines = printed.lines();
    let me = lines.next().unwrap().strip_prefix("me ").unwrap();
    let allowed: Vec<_> = lines
        .filter_map(|line| line.strip_prefix("Allow "))
        .collect();
    assert!(!allowed.is_empty(), "{printed}");
    // The person, the system and the administrators.
    for who in allowed {
        assert!(
            [me, "S-1-5-18", "S-1-5-32-544"].contains(&who),
            "{who} in {printed}"
        );
    }
}

/// All that is in a folder, at any depth.
fn under(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(under(&path));
        }
        found.push(path);
    }
    found.sort();
    found
}

/// As a person pastes it, at a terminal.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_code_is_not_shown_at_a_terminal() {
    use std::{
        ffi::OsStr,
        fs::File,
        io::{Read, Write},
        os::{fd::AsFd, unix::ffi::OsStrExt},
        sync::mpsc,
        thread,
    };

    use rustix::{
        pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt},
        termios::{LocalModes, tcgetattr},
    };

    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let terminal = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
    grantpt(&terminal).unwrap();
    unlockpt(&terminal).unwrap();
    let name = ptsname(&terminal, Vec::new()).unwrap();
    let other_end = File::options()
        .read(true)
        .write(true)
        .open(OsStr::from_bytes(name.as_bytes()))
        .unwrap();
    let mut program = program(&aws, home.path(), &["register"]);
    program
        .stdin(other_end.try_clone().unwrap())
        .stdout(other_end.try_clone().unwrap())
        .stderr(other_end);
    // Between the two processes, it calls the system only.
    unsafe {
        program.pre_exec(|| {
            rustix::process::setsid()?;
            rustix::process::ioctl_tiocsctty(std::io::stdin().as_fd())?;
            Ok(())
        });
    }
    let mut running = program.spawn().unwrap();
    // This end of the other end is closed with it.
    drop(program);

    let mut person = File::from(terminal);
    let mut screen = person.try_clone().unwrap();
    let (shown, seen) = mpsc::channel();
    // It ends when the program does.
    thread::spawn(move || {
        let mut bytes = [0; 4096];
        while let Ok(count @ 1..) = screen.read(&mut bytes) {
            let text = String::from_utf8_lossy(&bytes[..count]).into_owned();
            let _ = shown.send(text);
        }
    });
    let mut screen = String::new();
    let next = |screen: &mut String| {
        let text = seen.recv_timeout(Duration::from_secs(10));
        text.map(|text| screen.push_str(&text)).is_ok()
    };
    while !screen.contains("not shown") {
        assert!(next(&mut screen), "{screen:?}");
    }
    // The prompt is there first, and a person is not that fast.
    for _ in 0..100 {
        let modes = tcgetattr(&person).unwrap().local_modes;
        if !modes.contains(LocalModes::ECHO) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let code = code(TUNNEL, "home").secret();
    person.write_all(format!("{code}\n").as_bytes()).unwrap();
    let ended = timeout(Duration::from_secs(20), running.wait()).await;
    assert!(ended.unwrap().unwrap().success());
    while !screen.contains("zae-tunnel run") {
        assert!(next(&mut screen), "{screen:?}");
    }

    assert!(screen.contains("Registered home."), "{screen:?}");
    // Not a piece of it.
    assert!(!screen.contains(&code[..8]), "{screen:?}");
}
