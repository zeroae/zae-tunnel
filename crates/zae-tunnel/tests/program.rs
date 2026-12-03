//! The program, run as a process of its own against the client crate's stand-in for
//! a deployment.

#[path = "../../zae-tunnel-client/tests/stand_in/mod.rs"]
mod stand_in;

use std::{path::Path, process::Stdio, time::Duration};

use serde_json::json;
use stand_in::{Deployment, files, get, sign_in_at};
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    process::Command,
    time::timeout,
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

/// Runs `sign-in`, and signs in at the address it prints.
async fn sign_in(home: &Path, broker: &str) -> Run {
    sign_in_with(program(home, &["sign-in", broker])).await
}

async fn sign_in_with(mut program: Command) -> Run {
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
        let page = get(&sign_in_at(&address).await).await;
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

    let run = sign_in(home.path(), &deployment.url).await;

    assert!(run.succeeded, "{run:?}");
    assert_eq!(run.stdout, format!("Signed in to {}.\n", deployment.url));
    // The browser did not open, and the address was enough.
    assert!(run.stderr.contains("could not be opened"), "{run:?}");

    let later = self::run(home.path(), &["status", &deployment.url]).await;
    assert!(later.succeeded, "{later:?}");
    assert_eq!(later.stdout, format!("Signed in to {}.\n", deployment.url));
    assert_eq!(later.stderr, "");
    assert_eq!(
        deployment.state().token_requests[1]["grant_type"],
        "refresh_token"
    );
}

#[tokio::test]
async fn no_token_and_no_code_is_printed() {
    let deployment = Deployment::start().await;
    let home = tempfile::tempdir().unwrap();

    let first = sign_in(home.path(), &deployment.url).await;
    let second = run(home.path(), &["status", &deployment.url]).await;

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

    let run = run(home.path(), &["status", &url]).await;
    assert!(!run.succeeded);
    assert_eq!(run.stdout, "");
    assert!(run.stderr.starts_with("sign-in needed: "), "{run:?}");
    let next = format!("zae-tunnel sign-in {url}");
    assert!(run.stderr.contains(&next), "{run:?}");

    deployment.stop();
    let run = self::run(home.path(), &["sign-in", &url]).await;
    assert!(!run.succeeded);
    assert!(run.stderr.starts_with("broker unreachable: "), "{run:?}");

    let run = self::run(home.path(), &["sign-in", "not-a-url"]).await;
    assert!(!run.succeeded);
    assert!(run.stderr.starts_with("broker unreachable: "), "{run:?}");
}

#[tokio::test]
async fn a_renewal_that_fails_is_printed_by_its_name() {
    let (deployment, home) = signed_in().await;
    let url = deployment.url.clone();
    deployment.state().refresh_tokens.clear();

    let run = run(home.path(), &["status", &url]).await;
    assert!(!run.succeeded);
    assert!(run.stderr.starts_with("sign-in needed: "), "{run:?}");

    deployment.stop();
    let run = self::run(home.path(), &["status", &url]).await;
    assert!(!run.succeeded);
    assert!(run.stderr.starts_with("broker unreachable: "), "{run:?}");
}

#[tokio::test]
async fn signing_out_removes_what_is_kept() {
    let (deployment, home) = signed_in().await;
    assert_eq!(files(home.path()).len(), 1);

    for _ in 0..2 {
        let run = run(home.path(), &["sign-out", &deployment.url]).await;
        assert!(run.succeeded, "{run:?}");
        assert_eq!(run.stdout, format!("Signed out of {}.\n", deployment.url));
        assert_eq!(files(home.path()), []);
    }
    let run = run(home.path(), &["status", &deployment.url]).await;
    assert!(run.stderr.starts_with("sign-in needed: "), "{run:?}");
    assert_eq!(deployment.state().revocations.len(), 1);
}

#[tokio::test]
async fn a_sign_out_that_could_not_revoke_says_so_and_removes_what_is_kept() {
    let (deployment, home) = signed_in().await;
    deployment.stop();

    let run = run(home.path(), &["sign-out", &deployment.url]).await;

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
    let mut program = program(home.path(), &["sign-in", &deployment.url]);
    program
        .env_remove("ZAE_TUNNEL_CONFIG_DIR")
        .env("HOME", home.path());
    let run = sign_in_with(program).await;
    assert!(run.succeeded, "{run:?}");

    let (file, _) = files(home.path()).pop().unwrap();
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
        let mut program = program(home.path(), &[command, &deployment.url]);
        program.env_remove("ZAE_TUNNEL_CONFIG_DIR");
        program
    };

    let run = sign_in_with(local("sign-in")).await;
    let after_sign_in = kept();
    let signed_out = local("sign-out").output().await.unwrap();

    assert!(run.succeeded, "{run:?}");
    assert_eq!(after_sign_in, 1);
    assert!(signed_out.status.success(), "{signed_out:?}");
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

    let mapping = |name: &str, port| json!({"name": name, "host": "127.0.0.1", "port": port});
    deployment.state().tunnels.push(json!({
        "name": "desk",
        "mappings": [mapping("web", 8080), mapping("ssh", 22)],
    }));
    deployment.state().tunnels.push(json!({
        "name": "odd",
        "mappings": [
            {"name": "six", "host": "::1", "port": 80},
            // What a box reports neither controls the terminal nor forges a line.
            {"name": "caf\u{e9}'s\u{1b}[2J\nhome", "host": "a\u{202e}b\u{7}", "port": 1},
        ],
    }));
    let listed = run(home.path(), &["tunnels", url]).await;
    assert!(listed.succeeded, "{listed:?}");
    assert_eq!(
        listed.stdout,
        "home\n  not registered yet: its code holds for 10 minutes more\n  no mappings\n\
         desk\n  web  127.0.0.1:8080\n  ssh  127.0.0.1:22\n\
         odd\n  six  [::1]:80\n  caf\u{e9}'s\\u{1b}[2J\\nhome  a\\u{202e}b\\u{7}:1\n",
    );
    assert_eq!(listed.stderr, "");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn an_output_that_cannot_be_written_is_a_failure_and_no_panic() {
    let (deployment, home) = signed_in().await;
    let mut program = program(home.path(), &["status", &deployment.url]);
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
        let next = format!("zae-tunnel sign-in {url}");
        assert!(run.stderr.contains(&next), "{run:?}");
    }
}

#[tokio::test]
async fn the_help_says_what_the_commands_do() {
    let home = tempfile::tempdir().unwrap();

    let help = run(home.path(), &["--help"]).await;
    assert!(help.succeeded);
    for said in [
        "register",
        "run",
        "sign-in",
        "sign-out",
        "status",
        "registration-code",
        "tunnels",
        "ZAE_TUNNEL_CONFIG_DIR",
        "ZAE_TUNNEL_BROWSER",
    ] {
        assert!(help.stdout.contains(said), "{said} in {help:?}");
    }
    for command in [
        "sign-in",
        "sign-out",
        "status",
        "registration-code",
        "tunnels",
    ] {
        let help = run(home.path(), &[command, "--help"]).await;
        assert!(help.stdout.contains("<BROKER>"), "{help:?}");
    }
}
