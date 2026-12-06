//! The program, run as a process of its own against the client crate's stand-in for
//! a deployment.

#[path = "../../zae-tunnel-client/tests/stand_in/mod.rs"]
mod stand_in;

// The agent at the other end of a session.
#[allow(dead_code)]
#[path = "joined/ends.rs"]
mod ends;

use std::{net::SocketAddr, path::Path, process::Stdio, time::Duration};

use ends::Ends;
use serde_json::json;
use stand_in::{Deployment, Page, files, get, merge, sign_in_at, sign_out_at};
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines},
    net::TcpStream,
    process::{Child, ChildStderr, ChildStdout, Command},
    time::{Instant, timeout},
};

/// The program with nothing of this process's environment, so with no AWS
/// credentials to find, and with a browser that does not exist.
fn program(home: &Path, arguments: &[&str]) -> Command {
    let mut program = Command::new(env!("CARGO_BIN_EXE_zae-tunnel"));
    program
        .args(arguments)
        .env_clear()
        .env("ZAE_TUNNEL_CONFIG_DIR", home)
        .env("ZAE_TUNNEL_BROWSER", home.join("no-such-browser"))
        .stdin(Stdio::null())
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

async fn run(home: &Path, arguments: &[&str]) -> Run {
    let output = program(home, arguments).output();
    let output = timeout(Duration::from_secs(20), output).await;
    let output = output.expect("the program does not end").unwrap();
    Run {
        succeeded: output.status.success(),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

/// Runs `auth login`, and signs in at the address it prints.
async fn sign_in(home: &Path, broker: &str) -> Run {
    sign_in_with(program(home, &["auth", "login", broker])).await
}

async fn sign_in_with(program: Command) -> Run {
    with_browser(program, async |address| {
        get(&sign_in_at(&address).await).await
    })
    .await
}

/// Runs `auth logout`, and goes to the sign-out page it prints.
async fn sign_out(home: &Path, broker: &str) -> Run {
    sign_out_with(program(home, &["auth", "logout", broker])).await
}

async fn sign_out_with(program: Command) -> Run {
    with_browser(program, async |address| sign_out_at(&address).await).await
}

/// Runs the program, with a browser that does what `browser` does at the address it
/// prints.
async fn with_browser(mut program: Command, browser: impl AsyncFnOnce(String) -> Page) -> Run {
    let signed_in = async {
        let mut program = program.spawn().unwrap();
        let mut lines = BufReader::new(program.stderr.take().unwrap()).lines();
        let mut stderr = String::new();
        let address = loop {
            let line = lines.next_line().await.unwrap();
            let line = line.unwrap_or_else(|| panic!("no address in {stderr:?}"));
            stderr.extend([&line, "\n"]);
            if line.starts_with("http") {
                break line;
            }
        };
        let page = browser(address).await;
        assert_eq!(page.status, 200, "{page:?}");
        lines
            .into_inner()
            .read_to_string(&mut stderr)
            .await
            .unwrap();
        let output = program.wait_with_output().await.unwrap();
        Run {
            succeeded: output.status.success(),
            stdout: String::from_utf8(output.stdout).unwrap(),
            stderr,
        }
    };
    let signed_in = timeout(Duration::from_secs(20), signed_in).await;
    signed_in.expect("the program does not end")
}

async fn signed_in() -> (Deployment, TempDir) {
    let deployment = Deployment::start().await;
    let home = tempfile::tempdir().unwrap();
    let run = sign_in(home.path(), &deployment.url).await;
    assert!(run.succeeded, "{run:?}");
    (deployment, home)
}

#[tokio::test]
async fn a_person_signs_in_and_a_later_run_asks_nothing() {
    let deployment = Deployment::start().await;
    let home = tempfile::tempdir().unwrap();

    let url = &*deployment.url;

    let run = sign_in(home.path(), url).await;

    assert!(run.succeeded, "{run:?}");
    let first = format!("Signed in to {url}. It is the default broker.\n");
    assert_eq!(run.stdout, first);
    // The browser did not open, and the address was enough.
    assert!(run.stderr.contains("could not be opened"), "{run:?}");

    let later = self::run(home.path(), &["auth", "whoami"]).await;
    assert!(later.succeeded, "{later:?}");
    assert_eq!(
        later.stdout,
        format!("{url} (default): signed in as a-person\n")
    );
    assert_eq!(later.stderr, "");
    assert_eq!(
        deployment.state().token_requests[1]["grant_type"],
        "refresh_token"
    );
}

#[tokio::test]
async fn a_person_signs_in_to_several_brokers_and_switches_the_default() {
    let (work, home) = signed_in().await;
    let own = Deployment::start().await;
    let (work, own) = (&*work.url, &*own.url);
    let whoami = async || run(home.path(), &["auth", "whoami"]).await;

    let second = sign_in(home.path(), own).await;

    assert!(second.succeeded, "{second:?}");
    assert_eq!(second.stdout, format!("Signed in to {own}.\n"));
    let listed = whoami().await;
    assert!(listed.succeeded, "{listed:?}");
    assert_eq!(
        listed.stdout,
        format!("{work} (default): signed in as a-person\n{own}: signed in as a-person\n"),
    );

    // As a person may paste it.
    let pasted = format!("{}/", own.to_uppercase());
    let switched = run(home.path(), &["auth", "switch", &pasted]).await;
    assert!(switched.succeeded, "{switched:?}");
    assert_eq!(
        switched.stdout,
        format!("{own} is the default broker now.\n")
    );
    assert_eq!(
        whoami().await.stdout,
        format!("{work}: signed in as a-person\n{own} (default): signed in as a-person\n"),
    );

    let host = run(home.path(), &["auth", "switch", "tunnel.example.com"]).await;
    assert!(!host.succeeded, "{host:?}");
    assert_eq!(
        host.stderr,
        "nobody is signed in to tunnel.example.com on this machine\nTo sign in: zae-tunnel auth \
         login tunnel.example.com\n",
    );
    // Its URL is the same broker.
    let url = run(
        home.path(),
        &["auth", "switch", "https://Tunnel.Example.com:443/"],
    )
    .await;
    assert_eq!(url.stderr, host.stderr);
    assert!(whoami().await.stdout.contains(&format!("{own} (default)")));
}

#[tokio::test]
async fn signing_out_of_the_default_broker_leaves_none_until_the_next_sign_in() {
    let (work, home) = signed_in().await;
    let own = Deployment::start().await;
    let (work_url, own_url) = (&*work.url, &*own.url);
    assert!(sign_in(home.path(), own_url).await.succeeded);

    // With no broker named, the default.
    let out = sign_out_with(program(home.path(), &["auth", "logout"])).await;

    assert!(out.succeeded, "{out:?}");
    assert_eq!(
        out.stdout,
        format!(
            "Signed out of {work_url}. It was the default broker, and there is none now.\nTo \
             choose one: zae-tunnel auth switch BROKER\n"
        ),
    );
    assert_eq!(work.state().revocations.len(), 1);
    assert_eq!(own.state().revocations.len(), 0);
    let left = format!(
        "there is no default broker, since you signed out of it: name a broker, or make one \
         the default with zae-tunnel auth switch BROKER\nYou are signed in to:\n  {own_url}\n"
    );
    for command in ["login", "logout"] {
        let run = run(home.path(), &["auth", command]).await;
        assert!(!run.succeeded, "{run:?}");
        assert_eq!(run.stdout, "");
        assert_eq!(run.stderr, left);
    }
    let whoami = run(home.path(), &["auth", "whoami"]).await;
    assert_eq!(
        whoami.stdout,
        format!(
            "{own_url}: signed in as a-person\nThere is no default broker.\nTo choose one: \
             zae-tunnel auth switch BROKER\n"
        ),
    );

    let again = sign_in(home.path(), work_url).await;
    assert_eq!(
        again.stdout,
        format!("Signed in to {work_url}. It is the default broker.\n")
    );
    // With no broker named, the default again.
    let renewed = sign_in_with(program(home.path(), &["auth", "login"])).await;
    assert!(renewed.succeeded, "{renewed:?}");
    assert_eq!(renewed.stdout, format!("Signed in to {work_url}.\n"));
    let signed_in = |deployment: &Deployment| {
        let state = deployment.state();
        let requests = state.token_requests.iter();
        requests
            .filter(|it| it["grant_type"] == "authorization_code")
            .count()
    };
    assert_eq!((signed_in(&work), signed_in(&own)), (3, 1));
}

#[tokio::test]
async fn signing_out_of_every_broker_leaves_nothing_on_the_machine() {
    let (work, home) = signed_in().await;
    let own = Deployment::start().await;
    assert!(sign_in(home.path(), &own.url).await.succeeded);
    let both = ["auth", "logout", &work.url, "--all"];
    let refused = run(home.path(), &both).await;
    assert!(!refused.succeeded, "{refused:?}");

    let mut program = program(home.path(), &["auth", "logout", "--all"])
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(program.stderr.take().unwrap()).lines();
    let browser = async {
        // Each sign-out page, as a browser goes to it.
        while let Some(line) = lines.next_line().await.unwrap() {
            if line.starts_with("http") {
                assert_eq!(sign_out_at(&line).await.status, 200);
            }
        }
        program.wait_with_output().await.unwrap()
    };
    let output = timeout(Duration::from_secs(20), browser).await.unwrap();

    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!("Signed out of {}.\nSigned out of {}.\n", work.url, own.url),
    );
    assert_eq!(files(home.path()), []);
    for deployment in [&work, &own] {
        assert_eq!(deployment.state().revocations.len(), 1);
        assert_eq!(deployment.state().logouts.len(), 1);
    }
    let again = run(home.path(), &["auth", "logout", "--all"]).await;
    assert!(again.succeeded, "{again:?}");
    assert_eq!(again.stdout, "You are signed in to no broker.\n");
}

#[tokio::test]
async fn the_old_sign_in_commands_are_gone_and_no_variable_chooses_a_broker() {
    let deployment = Deployment::start().await;
    let home = tempfile::tempdir().unwrap();

    for command in ["sign-in", "status", "sign-out"] {
        let run = run(home.path(), &[command, &deployment.url]).await;
        assert!(!run.succeeded, "{run:?}");
        let said = format!("error: unrecognized subcommand '{command}'\n");
        assert!(run.stderr.starts_with(&said), "{run:?}");
    }
    let mut program = program(home.path(), &["auth", "login"]);
    program.env("ZAE_TUNNEL_BROKER", &deployment.url);
    let output = timeout(Duration::from_secs(20), program.output()).await;
    let output = output.unwrap().unwrap();

    assert!(!output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "name the broker to sign in to, by its host or URL: zae-tunnel auth login BROKER\n",
    );
    assert_eq!(deployment.state().asked, Vec::<String>::new());
}

#[tokio::test]
async fn no_token_and_no_code_is_printed() {
    let deployment = Deployment::start().await;
    let home = tempfile::tempdir().unwrap();

    let first = sign_in(home.path(), &deployment.url).await;
    let second = run(home.path(), &["auth", "whoami"]).await;

    let printed = [first.stdout, first.stderr, second.stdout, second.stderr].concat();
    let state = deployment.state();
    let mut secrets = state.access_tokens.clone();
    for request in &state.token_requests {
        for name in ["code", "code_verifier", "refresh_token"] {
            secrets.extend(request.get(name).cloned());
        }
    }
    assert_eq!(secrets.len(), 5);
    for secret in secrets {
        assert!(!printed.contains(&secret), "{secret} in {printed}");
    }
}

#[tokio::test]
async fn an_error_is_printed_by_its_name() {
    let home = tempfile::tempdir().unwrap();
    let deployment = Deployment::start().await;
    let url = deployment.url.clone();

    let run = run(home.path(), &["tunnels", &url]).await;
    assert!(!run.succeeded);
    assert_eq!(run.stdout, "");
    assert!(run.stderr.starts_with("sign-in needed: "), "{run:?}");
    let next = format!("zae-tunnel auth login {url}");
    assert!(run.stderr.contains(&next), "{run:?}");

    deployment.stop();
    let run = self::run(home.path(), &["auth", "login", &url]).await;
    assert!(!run.succeeded);
    assert!(run.stderr.starts_with("broker unreachable: "), "{run:?}");

    let run = self::run(home.path(), &["auth", "login", "not a host"]).await;
    assert!(!run.succeeded);
    assert!(run.stderr.starts_with("broker unreachable: "), "{run:?}");
}

#[tokio::test]
async fn a_renewal_that_fails_is_printed_by_its_name() {
    let (deployment, home) = signed_in().await;
    let url = deployment.url.clone();
    deployment.state().refresh_tokens.clear();

    let run = run(home.path(), &["auth", "whoami"]).await;
    assert!(!run.succeeded);
    let said = format!("{url} (default): sign-in needed: ");
    assert!(run.stderr.starts_with(&said), "{run:?}");

    deployment.stop();
    let run = self::run(home.path(), &["auth", "whoami"]).await;
    assert!(!run.succeeded);
    let said = format!("{url} (default): broker unreachable: ");
    assert!(run.stderr.starts_with(&said), "{run:?}");
}

#[tokio::test]
async fn signing_out_removes_what_is_kept() {
    let (deployment, home) = signed_in().await;
    assert_eq!(files(&home.path().join("sign-in")).len(), 1);

    for _ in 0..2 {
        let run = sign_out(home.path(), &deployment.url).await;
        assert!(run.succeeded, "{run:?}");
        assert_eq!(run.stdout, format!("Signed out of {}.\n", deployment.url));
        assert_eq!(files(home.path()), []);
    }
    let run = run(home.path(), &["auth", "whoami"]).await;
    assert!(!run.succeeded, "{run:?}");
    let said = "You are signed in to no broker.\nTo sign in: zae-tunnel auth login BROKER\n";
    assert_eq!(run.stderr, said);
    assert_eq!(deployment.state().revocations.len(), 1);
    assert_eq!(deployment.state().logouts.len(), 2);
}

#[tokio::test]
async fn signing_out_ends_the_sign_in_in_the_browser_too() {
    let (deployment, home) = signed_in().await;

    let run = sign_out(home.path(), &deployment.url).await;

    assert!(run.succeeded, "{run:?}");
    let said =
        "To sign out in the browser too, open this address in the browser you signed in with:";
    assert!(run.stderr.starts_with(said), "{run:?}");
    let address = format!("{}/logout?", deployment.url);
    assert!(run.stderr.contains(&address), "{run:?}");
    assert_eq!(deployment.state().logouts.len(), 1);
}

#[tokio::test]
async fn a_sign_out_that_could_not_end_the_browsers_sign_in_says_so_and_removes_what_is_kept() {
    let (deployment, home) = signed_in().await;
    // A broker from before it named its sign-out page.
    merge(
        &mut deployment.state().document["authorization_server"],
        &json!({"logout_endpoint": null}),
    );

    let run = run(home.path(), &["auth", "logout", &deployment.url]).await;

    assert!(!run.succeeded, "{run:?}");
    assert_eq!(run.stdout, "");
    assert!(run.stderr.starts_with("sign-out incomplete: "), "{run:?}");
    let reason = "the browser's sign-in may still hold: ";
    assert!(run.stderr.contains(reason), "{run:?}");
    assert_eq!(files(home.path()), []);
    assert_eq!(deployment.state().revocations.len(), 1);
}

#[tokio::test]
async fn a_sign_out_that_could_not_revoke_says_so_and_removes_what_is_kept() {
    let (deployment, home) = signed_in().await;
    deployment.stop();

    let run = run(home.path(), &["auth", "logout", &deployment.url]).await;

    assert!(!run.succeeded, "{run:?}");
    assert_eq!(run.stdout, "");
    assert!(run.stderr.starts_with("sign-out incomplete: "), "{run:?}");
    let reason = "the refresh token may still hold: broker unreachable: ";
    assert!(run.stderr.contains(reason), "{run:?}");
    assert_eq!(files(home.path()), []);
}

#[cfg(unix)]
#[tokio::test]
async fn a_sign_in_is_kept_in_the_users_own_configuration_folder() {
    use std::os::unix::fs::PermissionsExt;

    let deployment = Deployment::start().await;
    let home = tempfile::tempdir().unwrap();
    let mut program = program(home.path(), &["auth", "login", &deployment.url]);
    program
        .env_remove("ZAE_TUNNEL_CONFIG_DIR")
        .env("HOME", home.path());
    let run = sign_in_with(program).await;
    assert!(run.succeeded, "{run:?}");

    let files = files(home.path()).into_iter().map(|(file, _)| file);
    let file = files.filter(|file| file.parent().unwrap().ends_with("sign-in"));
    let [file] = file.collect::<Vec<_>>().try_into().unwrap();
    let folder = if cfg!(target_os = "macos") {
        "Library/Application Support/zae-tunnel/sign-in"
    } else {
        ".config/zae-tunnel/sign-in"
    };
    assert_eq!(file.parent().unwrap(), home.path().join(folder));
    let mode = file.metadata().unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

/// No variable moves the local profile folder, so this is the real one.
#[cfg(windows)]
#[tokio::test]
async fn a_sign_in_is_kept_in_the_local_profile_folder() {
    let local = std::env::var_os("LOCALAPPDATA").expect("there is a local profile folder");
    let folder = Path::new(&local).join("zae-tunnel").join("sign-in");
    let deployment = Deployment::start().await;
    let port = deployment.url.rsplit_once(':').unwrap().1.to_owned();
    // Only this deployment's, whatever else the person has signed in to.
    let kept = || {
        let files = files(&folder).into_iter();
        files
            .filter(|(file, _)| file.to_string_lossy().ends_with(&format!("-{port}.json")))
            .count()
    };
    let home = tempfile::tempdir().unwrap();
    let local = |command| {
        let mut program = program(home.path(), &["auth", command, &deployment.url]);
        program.env_remove("ZAE_TUNNEL_CONFIG_DIR");
        program
    };

    let run = sign_in_with(local("login")).await;
    let after_sign_in = kept();
    let signed_out = sign_out_with(local("logout")).await;

    assert!(run.succeeded, "{run:?}");
    assert_eq!(after_sign_in, 1);
    assert!(signed_out.succeeded, "{signed_out:?}");
    assert_eq!(kept(), 0);
}

#[tokio::test]
async fn an_owner_gets_a_code_to_paste_and_sees_the_tunnel_listed() {
    let (deployment, home) = signed_in().await;
    let url = &*deployment.url;

    let none = run(home.path(), &["tunnels", url]).await;
    assert!(none.succeeded, "{none:?}");
    assert_eq!(none.stdout, "You have no tunnels.\n");

    let code = run(home.path(), &["registration-code", url, "home"]).await;
    assert!(code.succeeded, "{code:?}");
    // Alone, so that it can be copied or piped whole.
    let given = deployment.state().registration_codes[0].clone();
    assert_eq!(code.stdout, format!("{given}\n"));
    assert!(!code.stderr.contains(&given), "{code:?}");
    assert!(code.stderr.contains("home"), "{code:?}");
    assert!(code.stderr.contains("10 minutes"), "{code:?}");
    let says = "Paste this code on home's device within 10 minutes to register it.";
    assert!(code.stderr.contains(says), "{code:?}");

    let service = |name: &str, port| json!({"name": name, "host": "127.0.0.1", "port": port});
    deployment.state().tunnels.push(json!({
        "name": "desk",
        "services": [service("web", 8080), service("ssh", 22)],
    }));
    deployment.state().tunnels.push(json!({
        "name": "odd",
        "services": [
            {"name": "six", "host": "::1", "port": 80},
            // What no broker lists neither controls the terminal nor forges a line.
            {"name": "caf\u{e9}'s\u{1b}[2J\nhome", "host": "a\u{202e}b\u{7}", "port": 1},
        ],
    }));
    let listed = run(home.path(), &["tunnels", url]).await;
    assert!(listed.succeeded, "{listed:?}");
    assert_eq!(
        listed.stdout,
        "home\n  not registered yet: its code holds for 10 minutes more\n  no services\n\
         desk\n  ssh  127.0.0.1:22\n  web  127.0.0.1:8080\n\
         odd\n  six  [::1]:80\n",
    );
    assert_eq!(listed.stderr, "");
}

#[tokio::test]
async fn an_owner_removes_a_tunnel_through_the_broker_from_any_machine() {
    let (deployment, home) = signed_in().await;
    let url = &*deployment.url;
    for name in ["home", "desk"] {
        let code = run(home.path(), &["registration-code", url, name]).await;
        assert!(code.succeeded, "{code:?}");
    }

    let removed = run(home.path(), &["remove", url, "home"]).await;

    assert!(removed.succeeded, "{removed:?}");
    assert_eq!(removed.stdout, "Removed home. Its sessions have ended.\n");
    let listed = run(home.path(), &["tunnels", url]).await;
    assert!(listed.stdout.starts_with("desk\n"), "{listed:?}");
    let again = run(home.path(), &["remove", url, "home"]).await;
    assert!(!again.succeeded);
    assert_eq!(again.stdout, "");
    assert_eq!(
        again.stderr,
        "no such service: you have no tunnel named home\n"
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn an_output_that_cannot_be_written_is_a_failure_and_no_panic() {
    let (_deployment, home) = signed_in().await;
    let mut program = program(home.path(), &["auth", "whoami"]);
    let full = std::fs::File::options().write(true).open("/dev/full");
    program.stdout(full.unwrap());

    // `output` would put a pipe in its place.
    let program = program.spawn().unwrap();
    let output = program.wait_with_output().await.unwrap();

    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.starts_with("the output cannot be written: "),
        "{stderr}"
    );
}

#[tokio::test]
async fn a_refusal_of_the_brokers_is_printed_by_its_name() {
    let (deployment, home) = signed_in().await;
    let url = &*deployment.url;
    let ask = async |name| run(home.path(), &["registration-code", url, name]).await;
    assert!(ask("home").await.succeeded);

    let taken = ask("home").await;
    assert!(!taken.succeeded);
    assert_eq!(taken.stdout, "");
    assert!(taken.stderr.starts_with("name taken: "), "{taken:?}");

    let invalid = ask("Home").await;
    assert!(!invalid.succeeded);
    assert!(invalid.stderr.starts_with("invalid name: "), "{invalid:?}");

    let capped = json!({
        "error": "cap_reached",
        "message": "you can get 10 registration codes within 10 minutes: ask again in 7 minutes",
        "retry_after": 405,
    });
    let capped = (429, "application/json", capped.to_string());
    deployment.state().answers.insert("/tunnels", capped);
    let capped = ask("desk").await;
    assert!(!capped.succeeded);
    assert_eq!(capped.stdout, "");
    assert_eq!(
        capped.stderr,
        "cap reached: you can get 10 registration codes within 10 minutes: ask again in 7 \
         minutes\n",
    );

    // The token the sign-in gives is one the broker takes no more.
    let refused = r#"{"message":"Unauthorized"}"#.to_owned();
    let refused = (401, "application/json", refused);
    deployment.state().answers.insert("/tunnels", refused);
    for arguments in [&["tunnels", url][..], &["registration-code", url, "desk"]] {
        let run = run(home.path(), arguments).await;
        assert!(!run.succeeded);
        assert!(run.stderr.starts_with("sign-in needed: "), "{run:?}");
        let next = format!("zae-tunnel auth login {url}");
        assert!(run.stderr.contains(&next), "{run:?}");
    }
}

/// `connect` as it runs, and where it says that it listens.
struct Connected {
    address: SocketAddr,
    /// What it prints for a person.
    said: Lines<BufReader<ChildStderr>>,
    /// What it prints besides.
    rest: Lines<BufReader<ChildStdout>>,
    program: Child,
}

impl Connected {
    async fn start(mut program: Command) -> Connected {
        let mut program = program.spawn().unwrap();
        let mut lines = BufReader::new(program.stdout.take().unwrap()).lines();
        let line = timeout(Duration::from_secs(20), lines.next_line()).await;
        let line = line.expect("it prints no address").unwrap();
        let mut said = BufReader::new(program.stderr.take().unwrap()).lines();
        let Some(line) = line else {
            panic!("no address: {:?}", said.next_line().await);
        };
        Connected {
            address: line.parse().unwrap(),
            said,
            rest: lines,
            program,
        }
    }

    /// The next line that it prints for a person.
    async fn says(&mut self) -> String {
        let line = timeout(Duration::from_secs(20), self.said.next_line()).await;
        let line = line.expect("it says nothing more").unwrap();
        line.expect("it is gone")
    }

    /// What an HTTP client that knows nothing of any tunnel gets.
    async fn fetch(&self, path: &str) -> std::io::Result<String> {
        let mut connection = TcpStream::connect(self.address).await?;
        let request = format!("GET {path} HTTP/1.1\r\nhost: app\r\nconnection: close\r\n\r\n");
        connection.write_all(request.as_bytes()).await?;
        let mut answer = String::new();
        let read = timeout(
            Duration::from_secs(20),
            connection.read_to_string(&mut answer),
        );
        read.await.expect("it has no end")?;
        Ok(answer)
    }
}

/// Somebody who is signed in to a deployment, and an agent of their tunnel's.
async fn signed_in_with_an_agent() -> (Deployment, TempDir, Ends) {
    let (deployment, home) = signed_in().await;
    let ends = Ends::start().await;
    let broker = ends.client.broker().to_owned();
    deployment.state().sessions = Some((broker, "the-access-token"));
    (deployment, home, ends)
}

#[tokio::test]
async fn connect_prints_a_port_that_leads_to_an_app_on_a_device() {
    let (deployment, home, ends) = signed_in_with_an_agent().await;
    ends.add_app_service("http").await;
    let arguments = ["connect", &deployment.url, "home", "http"];

    let mut connected = Connected::start(program(home.path(), &arguments)).await;

    assert!(connected.address.ip().is_loopback());
    let said = connected.says().await;
    assert!(said.contains("the service http of home"), "{said}");
    assert!(
        said.contains("Any program on this machine can use it"),
        "{said}"
    );
    assert_eq!(ends.state().asked.len(), 0);

    for _ in 0..2 {
        let answer = connected.fetch("/source/24").await.unwrap();
        assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
        assert!(answer.contains("\u{1}\0\0\0\0\0\0\0\u{2}"), "{answer}");
    }
    assert_eq!(ends.state().asked.len(), 1);

    // An error's name, and the agent's reason.
    ends.unmaps("http");
    connected.fetch("/").await.unwrap_err();
    let mut said = connected.says().await;
    assert_eq!(said, "refused: service unknown");
    // The broker's.
    ends.end_sessions();
    let refusal = json!({"error": "tunnel_offline", "message": "why"});
    while said != "tunnel offline: why" {
        let refusal = (409, refusal.clone());
        ends.state().refusals.insert("/sessions", refusal);
        connected.fetch("/").await.unwrap_err();
        said = connected.says().await;
    }
    // It runs on.
    assert!(connected.program.try_wait().unwrap().is_none());
    ends.add_app_service("http").await;
    ends.state().refusals.clear();
    let answer = connected.fetch("/source/24").await.unwrap();
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
}

#[tokio::test]
async fn connect_prints_a_cap_and_aws_s_limit_on_starts_by_name() {
    let (deployment, home, ends) = signed_in_with_an_agent().await;
    ends.add_app_service("http").await;
    let arguments = ["connect", &deployment.url, "home", "http"];
    let mut connected = Connected::start(program(home.path(), &arguments)).await;
    connected.says().await;
    let reason = "you can have 10 live sessions: end one, or ask again in 1 minute";
    let capped = json!({"error": "cap_reached", "message": reason, "retry_after": 60});
    let busy = json!({"error": "busy", "message": "why"});

    for (status, refusal, expected) in [
        (503, busy, "busy: why".to_owned()),
        (429, capped, format!("cap reached: {reason}")),
    ] {
        ends.state().refusals.insert("/sessions", (status, refusal));
        connected.fetch("/").await.unwrap_err();
        assert_eq!(connected.says().await, expected);
    }
    assert!(connected.program.try_wait().unwrap().is_none());
}

#[tokio::test]
async fn connect_fails_at_once_for_a_service_that_is_not_the_callers() {
    let (deployment, home, ends) = signed_in_with_an_agent().await;
    let none = json!({"error": "no_such_service", "message": "you have none"});
    ends.state().refusals.insert("/check", (404, none));
    deployment.state().asked.clear();
    let connect = ["connect", &*deployment.url, "hoem", "http"];

    let misspelt = run(home.path(), &connect).await;

    assert!(!misspelt.succeeded, "{misspelt:?}");
    assert_eq!(misspelt.stdout, "");
    assert_eq!(misspelt.stderr, "no such service: you have none\n");
    let checked = json!({"tunnel": "hoem", "service": "http"});
    assert_eq!(ends.state().checked, [checked]);
    assert_eq!(ends.state().asked.len(), 0);
    assert!(!deployment.state().asked.iter().any(|it| it == "/sessions"));

    let signed_out = sign_out(home.path(), &deployment.url).await;
    assert!(signed_out.succeeded, "{signed_out:?}");
    let run = run(home.path(), &connect).await;
    assert!(!run.succeeded, "{run:?}");
    assert!(run.stderr.starts_with("sign-in needed: "), "{run:?}");
    let next = format!("zae-tunnel auth login {}", deployment.url);
    assert!(run.stderr.contains(&next), "{run:?}");
}

#[tokio::test]
async fn connect_listens_where_it_is_told() {
    let (deployment, home, _ends) = signed_in_with_an_agent().await;
    let connect = ["connect", &*deployment.url, "home", "http"];
    let first = Connected::start(program(home.path(), &connect)).await;
    let port = first.address.port().to_string();

    let taken = run(home.path(), &[&connect[..], &["--port", &port]].concat()).await;
    assert!(!taken.succeeded, "{taken:?}");
    assert!(taken.stderr.starts_with("port unavailable: "), "{taken:?}");

    let Connected { mut program, .. } = first;
    program.kill().await.unwrap();
    let everywhere = [&connect[..], &["--port", &port, "--address", "0.0.0.0"]].concat();
    let mut everywhere = Connected::start(self::program(home.path(), &everywhere)).await;
    assert_eq!(everywhere.address.to_string(), format!("0.0.0.0:{port}"));
    let said = everywhere.says().await;
    assert!(
        said.contains("whoever reaches it over the network"),
        "{said}"
    );
}

#[tokio::test]
async fn connect_sends_at_the_cap_it_is_told() {
    let (deployment, home, ends) = signed_in_with_an_agent().await;
    ends.add_app_service("sink").await;
    let connect = ["connect", &*deployment.url, "home", "sink"];
    for none in ["0", "-1", "1MB", ""] {
        let cap = format!("--rate-cap={none}");
        let refused = run(home.path(), &[&connect[..], &[&cap]].concat()).await;
        assert!(!refused.succeeded, "{refused:?}");
        assert!(refused.stderr.contains("--rate-cap"), "{refused:?}");
    }

    let capped = [&connect[..], &["--rate-cap", "200000"]].concat();
    let connected = Connected::start(program(home.path(), &capped)).await;
    let mut connection = TcpStream::connect(connected.address).await.unwrap();
    let began = Instant::now();
    connection.write_all(b"300000\n").await.unwrap();
    connection.write_all(&[7; 300_000]).await.unwrap();
    let mut report = String::new();
    let read = connection.read_to_string(&mut report);
    timeout(Duration::from_secs(20), read)
        .await
        .unwrap()
        .unwrap();

    assert!(report.starts_with("300000 "), "{report}");
    // As 300,000 bytes take at 200,000 a second, but for those that go at once.
    let took = began.elapsed();
    assert!(took > Duration::from_millis(1350), "{took:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn connect_runs_until_it_is_stopped() {
    let (deployment, home, ends) = signed_in_with_an_agent().await;
    ends.add_app_service("http").await;
    let connect = ["connect", &*deployment.url, "home", "http"];
    let mut connected = Connected::start(program(home.path(), &connect)).await;
    let answer = connected.fetch("/source/24").await.unwrap();
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");

    let pid = connected.program.id().unwrap().try_into().unwrap();
    let pid = rustix::process::Pid::from_raw(pid).unwrap();
    rustix::process::kill_process(pid, rustix::process::Signal::INT).unwrap();

    let ended = timeout(Duration::from_secs(20), connected.program.wait()).await;
    let ended = ended.expect("it does not stop").unwrap();
    assert!(ended.success(), "{ended}");
    let rest = connected.rest.next_line().await.unwrap();
    assert_eq!(rest.as_deref(), Some("Stopped."));
    TcpStream::connect(connected.address).await.unwrap_err();
    // Its session is over.
    let terminated = json!({"session": "session-1"});
    assert_eq!(ends.state().terminated, [terminated]);
    assert!(ends.state().service_at().is_empty());
}

#[tokio::test]
async fn the_help_says_what_the_commands_do() {
    let home = tempfile::tempdir().unwrap();

    let help = run(home.path(), &["--help"]).await;
    assert!(help.succeeded);
    let tunnels = help.stdout.find("\nTunnels:\n").expect("tunnels first");
    let groups = help
        .stdout
        .find("\nCommand groups:\n")
        .expect("then groups");
    let options = help.stdout.find("\nOptions:\n").expect("then options");
    let names = help
        .stdout
        .find("\nA broker is named by its host")
        .expect("then names");
    let environment = help
        .stdout
        .find("\nEnvironment:\n")
        .expect("then the environment");
    assert!(tunnels < groups && groups < options && options < names && names < environment);
    for said in [
        "  register ",
        "  run ",
        "  registration-code ",
        "  tunnels ",
        "  connect ",
        "  remove ",
        "  unregister ",
        "  service ",
        "  agent ",
        "  auth ",
        "login, logout, whoami, switch",
        "ZAE_TUNNEL_CONFIG_DIR",
        "ZAE_TUNNEL_BROWSER",
    ] {
        assert!(help.stdout.contains(said), "{said} in {help:?}");
    }
    for gone in [
        "  sign-in",
        "  sign-out",
        "  status",
        "ZAE_TUNNEL_BROKER",
        "--broker",
    ] {
        assert!(!help.stdout.contains(gone), "{gone} in {help:?}");
    }
    let help = run(home.path(), &["auth", "login", "--help"]).await;
    assert!(help.stdout.contains("[BROKER]"), "{help:?}");
    assert!(help.stdout.contains("host"), "{help:?}");
    let help = run(home.path(), &["auth", "logout", "--help"]).await;
    assert!(help.stdout.contains("--all"), "{help:?}");
    for command in ["registration-code", "tunnels", "remove"] {
        let help = run(home.path(), &[command, "--help"]).await;
        assert!(help.stdout.contains("<BROKER>"), "{help:?}");
    }
    let help = run(home.path(), &["connect", "--help"]).await;
    for said in [
        "<BROKER> <TUNNEL> <SERVICE>",
        "--port",
        "--address",
        "--rate-cap",
        "Any program on this machine can use the port",
    ] {
        assert!(help.stdout.contains(said), "{said} in {help:?}");
    }
}
