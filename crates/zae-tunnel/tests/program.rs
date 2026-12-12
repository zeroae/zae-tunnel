//! The program, run as a process of its own against the client crate's stand-in for
//! a deployment.

#[path = "../../zae-tunnel-client/tests/stand_in/mod.rs"]
mod stand_in;

// The ports the tests take for listeners.
mod ports;

// The agent at the other end of a session.
#[allow(dead_code)]
#[path = "joined/ends.rs"]
mod ends;

use std::{net::SocketAddr, path::Path, process::Stdio, time::Duration};

use ends::Ends;
use ports::free_port;
use serde_json::json;
use stand_in::{Deployment, Page, files, get, merge, sign_in_at, sign_out_at};
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines},
    net::TcpStream,
    process::{Child, ChildStderr, ChildStdout, Command},
    time::{Instant, timeout},
};
use zae_tunnel_agent::Lock;
use zae_tunnel_client::COMMAND_LINE_CLIENT_DOCUMENT;
use zae_tunnel_core::grant::Protocol;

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
    /// The code it exited with, where it exited and was not stopped by a signal.
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

async fn run(home: &Path, arguments: &[&str]) -> Run {
    let output = program(home, arguments).output();
    let output = timeout(Duration::from_secs(20), output).await;
    let output = output.expect("the program does not end").unwrap();
    Run {
        succeeded: output.status.success(),
        code: output.status.code(),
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
            code: output.status.code(),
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
async fn signing_out_of_every_broker_keeps_a_sign_in_made_meanwhile() {
    let (work, home) = signed_in().await;
    let own = Deployment::start().await;
    let program = program(home.path(), &["auth", "logout", "--all"]);

    // While the browser is at the first sign-out page, another terminal signs in.
    let run = with_browser(program, async |address| {
        assert!(sign_in(home.path(), &own.url).await.succeeded);
        sign_out_at(&address).await
    })
    .await;

    assert!(run.succeeded, "{run:?}");
    assert_eq!(run.stdout, format!("Signed out of {}.\n", work.url));
    let whoami = said(home.path(), &["auth", "whoami"]).await;
    assert!(
        whoami.starts_with(&format!("{}: signed in as ", own.url)),
        "{whoami}"
    );
}

#[tokio::test]
async fn the_old_sign_in_commands_are_gone_and_no_variable_chooses_a_broker() {
    let deployment = Deployment::start().await;
    let home = tempfile::tempdir().unwrap();

    for command in ["sign-in", "status", "sign-out", "tunnels"] {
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
async fn the_old_tunnel_commands_are_gone_with_no_alias() {
    let (deployment, home) = signed_in().await;
    let url = &*deployment.url;
    said(home.path(), &["create", "home"]).await;
    let asked = deployment.state().asked.len();

    for old in [
        &["registration-code", url, "desk"][..],
        &["register"],
        &["remove", url, "home"],
        &["unregister", "home"],
    ] {
        let run = run(home.path(), old).await;
        assert!(!run.succeeded, "{run:?}");
        let said = format!("error: unrecognized subcommand '{}'\n", old[0]);
        assert!(run.stderr.starts_with(&said), "{old:?}: {run:?}");
    }
    assert_eq!(deployment.state().asked.len(), asked);
    assert!(said(home.path(), &["list"]).await.contains("/home"));
}

#[tokio::test]
async fn the_old_connect_form_and_its_port_option_are_gone() {
    let (deployment, home) = signed_in().await;
    let url = &*deployment.url;
    home_with(&deployment, &["http"]);
    let asked = deployment.state().asked.len();

    let old = run(home.path(), &["connect", url, "home", "http"]).await;
    assert!(!old.succeeded, "{old:?}");
    assert_eq!(
        old.stderr,
        format!("{url} names no tunnel: name one as TUNNEL, or BROKER/TUNNEL\n")
    );
    let port = run(home.path(), &["connect", "home", "http", "--port", "8080"]).await;
    assert!(!port.succeeded, "{port:?}");
    let said = "error: unexpected argument '--port' found";
    assert!(port.stderr.starts_with(said), "{port:?}");
    assert_eq!(deployment.state().asked.len(), asked);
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

    let run = run(home.path(), &["list", &url]).await;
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
    let advice = format!("\nTo sign in: zae-tunnel auth login {url}\n");
    assert!(run.stderr.ends_with(&advice), "{run:?}");

    deployment.stop();
    for json in [false, true] {
        let arguments = [
            &["auth", "whoami"][..],
            if json { &["--json"] } else { &[] },
        ]
        .concat();
        let run = self::run(home.path(), &arguments).await;
        assert!(!run.succeeded);
        let said = format!("{url} (default): broker unreachable: ");
        assert!(run.stderr.starts_with(&said), "{run:?}");
        // A sign-in again mends no broker that does not answer.
        assert!(!run.stderr.contains("auth login"), "{run:?}");
    }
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

/// The command line signs in from the broker's host alone at an issuer outside the
/// deployment, as its own client document, and its sign-out says once what it leaves as it
/// is (spec #360, decisions 10, 49 and 56).
#[tokio::test]
async fn the_command_line_signs_in_as_its_own_client_document_and_says_what_a_sign_out_leaves() {
    let deployment = Deployment::outside().await;
    let document = "https://zeroae.github.io/zae-tunnel/oauth/cli.json";
    deployment.state().client_id = document.to_owned();
    merge(
        &mut deployment.state().metadata,
        &json!({"revocation_endpoint": null}),
    );
    let home = tempfile::tempdir().unwrap();

    let login = sign_in(home.path(), &deployment.url).await;
    assert!(login.succeeded, "{login:?}");
    let asked = deployment.state().token_requests.clone();
    assert_eq!(asked[0]["client_id"], document);
    let logout = run(home.path(), &["auth", "logout", &deployment.url]).await;

    assert!(logout.succeeded, "{logout:?}");
    assert!(
        logout.stderr.contains("lists no revocation_endpoint"),
        "{logout:?}"
    );
    assert!(logout.stderr.contains("left as it is"), "{logout:?}");
    assert_eq!(files(home.path()), []);
}

/// The command line's client document as the repository holds it, which the handbook's
/// archive publishes at the address that is its `client_id` (spec #360, decision 56;
/// `scripts/version_handbook.py`).
fn client_document() -> serde_json::Value {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../site-root/oauth/cli.json");
    let text = std::fs::read_to_string(&file)
        .unwrap_or_else(|error| panic!("{}: {error}", file.display()));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", file.display()))
}

/// An issuer that takes client documents reads the command line's and holds each request
/// to it: so what the program sends at a sign-in and at a renewal is what the document
/// lists, its client id, its redirect, its grants and its scope (spec #360, decision 56).
/// The scope is the one a broker lists by default, and the program asks for every scope
/// its broker lists (decision 49): the document covers no broker that lists another, and
/// `docs/develop.md` says what an operator of one does.
#[tokio::test]
async fn the_command_line_sends_what_its_published_client_document_lists() {
    let document = client_document();
    println!("the document: {document}");
    let listed = |member: &str| -> Vec<String> {
        let values = document[member].as_array();
        let values = values.unwrap_or_else(|| panic!("no list {member} in {document}"));
        let string = |value: &serde_json::Value| value.as_str().map(str::to_owned);
        values.iter().map(|value| string(value).unwrap()).collect()
    };
    // Its id is the address it is published at, and the one the program names.
    assert_eq!(document["client_id"], COMMAND_LINE_CLIENT_DOCUMENT);
    let deployment = Deployment::outside().await;
    deployment.state().client_id = COMMAND_LINE_CLIENT_DOCUMENT.to_owned();
    // A broker that lists the default scope and no other: the construct's `scope` where
    // none is given (`packages/zae-tunnel-cdk/src/broker.ts`), which is the issuer's own
    // (`zae_tunnel_issuer::SCOPE`).
    for lists in ["standard", "metadata"] {
        let mut state = deployment.state();
        let document = match lists {
            "standard" => state.standard.as_mut().unwrap(),
            _ => &mut state.metadata,
        };
        document["scopes_supported"] = json!(["tunnels"]);
    }
    let home = tempfile::tempdir().unwrap();

    let login = sign_in(home.path(), &deployment.url).await;
    assert!(login.succeeded, "{login:?}");
    // Every `auth token` renews at the issuer (decision 54).
    let renewal = run(home.path(), &["auth", "token"]).await;
    assert!(renewal.succeeded, "{renewal:?}");

    let state = deployment.state();
    let [authorization] = &state.authorizations[..] else {
        panic!("{:?}", state.authorizations);
    };
    println!("the authorization request: {authorization:?}");
    assert_eq!(authorization["client_id"], document["client_id"]);
    assert!(listed("response_types").contains(&authorization["response_type"]));
    // One redirect, on this machine: an issuer takes a loopback redirect at any port
    // (RFC 8252, section 7.3), and the system picks the program's.
    let [redirect] = &listed("redirect_uris")[..] else {
        panic!("not one redirect in {document}");
    };
    let mut sent = url::Url::parse(&authorization["redirect_uri"]).unwrap();
    let mut redirect = url::Url::parse(redirect).unwrap();
    assert!(sent.port().is_some() && redirect.port().is_some());
    sent.set_port(None).unwrap();
    redirect.set_port(None).unwrap();
    assert_eq!(sent.as_str(), redirect.as_str());
    assert_eq!(redirect.as_str(), "http://127.0.0.1/callback");

    // What it asks for at a broker of the default scope is the document's scope, whole:
    // an issuer that holds a client to its registered scopes refuses any other.
    assert_eq!(authorization["scope"], "tunnels");
    assert_eq!(document["scope"], authorization["scope"]);

    println!("the token requests: {:?}", state.token_requests);
    let mut grants = Vec::new();
    for request in &state.token_requests {
        assert_eq!(request["client_id"], document["client_id"]);
        // A public client: it sends no secret, and its document says so.
        assert!(!request.contains_key("client_secret"), "{request:?}");
        if request["grant_type"] == "authorization_code" {
            assert_eq!(request["redirect_uri"], authorization["redirect_uri"]);
        }
        grants.push(request["grant_type"].clone());
    }
    assert_eq!(document["token_endpoint_auth_method"], "none");
    // The code grant and renewal, each sent once here, and no other grant listed.
    assert_eq!(grants, ["authorization_code", "refresh_token"]);
    assert_eq!(listed("grant_types"), grants);
}

/// A broker of this release at an issuer outside the deployment, which takes the command
/// line's own client document as its client id.
async fn outside() -> Deployment {
    let deployment = Deployment::outside().await;
    deployment.state().client_id = "https://zeroae.github.io/zae-tunnel/oauth/cli.json".into();
    deployment
}

/// `auth whoami` shows the first of the access token's `preferred_username`, `username`
/// and `email`, or else its `sub` (spec #360, decision 53).
#[tokio::test]
async fn whoami_shows_the_first_name_the_access_token_holds_or_its_subject() {
    for (claims, shown) in [
        (
            json!({"preferred_username": "octocat", "username": "u-1", "email": "o@example.com"}),
            "octocat",
        ),
        (json!({"username": "u-1", "email": "o@example.com"}), "u-1"),
        (json!({"email": "o@example.com"}), "o@example.com"),
        (json!({}), "github:1001"),
        (json!({"sub": null}), "somebody the token does not name"),
    ] {
        let deployment = outside().await;
        deployment.state().claims = claims.clone();
        let home = tempfile::tempdir().unwrap();
        let login = sign_in(home.path(), &deployment.url).await;
        assert!(login.succeeded, "{login:?}");

        let run = run(home.path(), &["auth", "whoami"]).await;

        assert!(run.succeeded, "{claims} {run:?}");
        let said = format!("{} (default): signed in as {shown}\n", deployment.url);
        assert_eq!(run.stdout, said, "{claims}");
    }
}

/// `auth token` prints the access token and a newline on its standard output and nothing
/// else, for the broker named or the default one (spec #360, decision 54).
#[tokio::test]
async fn auth_token_prints_the_access_token_alone_for_the_broker_named_or_the_default_one() {
    let (deployment, home) = signed_in_outside().await;
    let url = deployment.url.clone();

    for arguments in [&["auth", "token", &url][..], &["auth", "token"]] {
        let run = run(home.path(), arguments).await;

        assert!(run.succeeded, "{arguments:?} {run:?}");
        let given = deployment.state().access_tokens.last().unwrap().clone();
        assert_eq!(run.stdout, format!("{given}\n"), "{arguments:?}");
        assert_eq!(run.stderr, "", "{arguments:?}");
    }
}

/// `auth token` prints the same at a terminal as to a pipe: the token and a newline, which
/// the terminal shows as a carriage return and a line feed (spec #360, decision 54).
#[cfg(target_os = "linux")]
#[tokio::test]
async fn auth_token_prints_the_access_token_alone_at_a_terminal() {
    use std::{ffi::OsStr, fs::File, io::Read, os::unix::ffi::OsStrExt};

    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};

    let (deployment, home) = signed_in_outside().await;
    let terminal = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
    grantpt(&terminal).unwrap();
    unlockpt(&terminal).unwrap();
    let name = ptsname(&terminal, Vec::new()).unwrap();
    let other_end = File::options()
        .write(true)
        .open(OsStr::from_bytes(name.as_bytes()))
        .unwrap();
    let mut program = program(home.path(), &["auth", "token"]);
    program.stdout(other_end);
    let mut terminal = File::from(terminal);
    // It ends when the program does, which holds the other end alone.
    let screen = std::thread::spawn(move || {
        let mut screen = Vec::new();
        let mut bytes = [0; 4096];
        while let Ok(count @ 1..) = terminal.read(&mut bytes) {
            screen.extend_from_slice(&bytes[..count]);
        }
        screen
    });

    let running = program.spawn().unwrap();
    drop(program);
    let output = timeout(Duration::from_secs(20), running.wait_with_output()).await;
    let output = output.expect("the program does not end").unwrap();
    let screen = screen.join().unwrap();

    assert!(output.status.success(), "{output:?}");
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
    let given = deployment.state().access_tokens.last().unwrap().clone();
    assert_eq!(String::from_utf8(screen).unwrap(), format!("{given}\r\n"));
}

/// Each call of `auth token` renews at the issuer, since a machine keeps no access token,
/// and keeps the refresh token that the issuer gave in place of the one it took (spec
/// #360, decision 54).
#[tokio::test]
async fn auth_token_renews_at_each_call_and_keeps_a_refresh_token_the_issuer_replaced() {
    let (deployment, home) = signed_in_outside().await;
    deployment.state().rotates = true;

    for _ in 0..3 {
        let renewals = deployment.state().token_requests.len();
        let run = run(home.path(), &["auth", "token"]).await;

        assert!(run.succeeded, "{run:?}");
        let state = deployment.state();
        assert_eq!(state.token_requests.len(), renewals + 1);
        assert_eq!(
            state.token_requests[renewals]["grant_type"],
            "refresh_token"
        );
        let given = state.access_tokens.last().unwrap();
        assert_eq!(run.stdout, format!("{given}\n"));
    }
}

/// `auth token` with no sign-in to give a token from prints nothing on its standard
/// output, with `--json` as without it, says "sign-in needed" on its standard error with
/// the command that signs in, and fails, as the other `auth` commands do (spec #360,
/// decisions 54 and 55).
#[tokio::test]
async fn auth_token_with_no_sign_in_prints_nothing_and_says_sign_in_needed() {
    for json in [&[][..], &["--json"]] {
        let deployment = outside().await;
        let url = deployment.url.clone();
        let home = tempfile::tempdir().unwrap();

        let nobody = run(home.path(), &[&["auth", "token"], json].concat()).await;
        // Another `auth` command that fails the same way, for the code it exits with.
        let whoami = run(home.path(), &["auth", "whoami"]).await;
        assert!(!whoami.succeeded, "{whoami:?}");
        let not_this_one = run(home.path(), &[&["auth", "token", &url], json].concat()).await;
        let login = sign_in(home.path(), &url).await;
        assert!(login.succeeded, "{login:?}");
        let sentence = format!("octocat is not admitted to {url}; ask its operator");
        let refusal = json!({"error": "invalid_grant", "error_description": sentence});
        let refusal = (400, "application/json", refusal.to_string());
        deployment.state().answers.insert("/oauth2/token", refusal);
        let refused = run(home.path(), &[&["auth", "token"], json].concat()).await;

        for (run, said) in [
            (
                nobody,
                "sign-in needed: you are signed in to no broker\nTo sign in: zae-tunnel auth \
                 login BROKER\n"
                    .to_owned(),
            ),
            (
                not_this_one,
                format!(
                    "sign-in needed: not signed in to {url}\nTo sign in: zae-tunnel auth login \
                     {url}\n"
                ),
            ),
            (
                refused,
                format!(
                    "sign-in needed: invalid_grant: {sentence}\nTo sign in: zae-tunnel auth \
                     login {url}\n"
                ),
            ),
        ] {
            assert!(!run.succeeded, "{json:?} {run:?}");
            assert_eq!(run.code, whoami.code, "{json:?} {run:?}");
            assert_eq!(run.stdout, "", "{json:?} {run:?}");
            assert_eq!(run.stderr, said, "{json:?}");
        }
    }
}

/// `auth token --json` prints one JSON document, with the access token and the seconds it
/// has left when the command printed it, as the token endpoint's `expires_in` says, and
/// nothing else (spec #360, decision 54 and user story 49).
#[tokio::test]
async fn auth_token_json_prints_the_token_and_the_seconds_the_answer_gives_it() {
    let (deployment, home) = signed_in_outside().await;
    let in_an_hour = unix_now() + 3600;
    deployment.state().token_answer = json!({"expires_in": 1234});
    deployment.state().claims = json!({"exp": in_an_hour});

    let started = Instant::now();
    let document = json(home.path(), &["auth", "token", "--json"]).await;
    let took = started.elapsed().as_secs() + 1;

    let given = deployment.state().access_tokens.last().unwrap().clone();
    let expires_in = document["expires_in"].as_u64().unwrap();
    assert_eq!(
        document,
        json!({"access_token": given, "expires_in": expires_in})
    );
    // Counted from the answer, somewhere in the run, and floored to whole seconds.
    assert!((1234 - took..=1234).contains(&expires_in), "{expires_in}");
}

/// `auth token --json` counts the seconds the token has left from its own `exp` where the
/// token endpoint's answer has no `expires_in` (spec #360, decisions 51 and 54).
#[tokio::test]
async fn auth_token_json_counts_the_seconds_from_the_tokens_exp_where_the_answer_has_none() {
    const LIFE: u64 = 2000;
    let (deployment, home) = signed_in_outside().await;
    let exp = unix_now() + LIFE;
    deployment.state().token_answer = json!({"expires_in": null});
    deployment.state().claims = json!({"exp": exp});

    let started = Instant::now();
    let document = json(home.path(), &["auth", "token", "--json"]).await;
    let took = started.elapsed().as_secs() + 1;

    let given = deployment.state().access_tokens.last().unwrap().clone();
    let expires_in = document["expires_in"].as_u64().unwrap();
    assert_eq!(
        document,
        json!({"access_token": given, "expires_in": expires_in})
    );
    // `exp` is LIFE seconds after a whole second at most a second before the run began, and
    // the program floors what is left when it prints: up to `took` + 1 seconds go.
    assert!(
        (LIFE - took - 1..=LIFE).contains(&expires_in),
        "{expires_in}"
    );
}

/// `auth token --json` says no seconds are left where neither the answer nor the token says
/// when it expires, as the client renews such a token at each call (spec #360, decision 51).
#[tokio::test]
async fn auth_token_json_says_no_seconds_are_left_where_nothing_says_when_the_token_expires() {
    let (deployment, home) = signed_in_outside().await;
    deployment.state().token_answer = json!({"expires_in": null});
    deployment.state().claims = json!({"exp": null});

    let document = json(home.path(), &["auth", "token", "--json"]).await;

    let given = deployment.state().access_tokens.last().unwrap().clone();
    assert_eq!(document, json!({"access_token": given, "expires_in": 0}));
}

/// The seconds since the epoch, on this machine's clock.
fn unix_now() -> u64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.unwrap().as_secs()
}

/// A client of release 0.1.1, as crates.io has it, takes the sign-in that the command line
/// keeps, and renews with it, as a Python package of 0.1.x beside a newer command line
/// would; and the command line takes what it kept in its place (spec #360, decision 51).
#[tokio::test]
async fn a_client_of_release_0_1_1_takes_the_sign_in_the_command_line_keeps() {
    let (deployment, home) = signed_in().await;
    deployment.state().rotates = true;
    let folder = home.path().join("sign-in");
    let released = zae_tunnel_client_0_1::SignIn::new(&deployment.url, &folder).unwrap();

    assert_eq!(released.addresses().unwrap(), [&*deployment.url]);
    let renewals = deployment.state().token_requests.len();
    released.access_token().await.unwrap();
    assert_eq!(deployment.state().token_requests.len(), renewals + 1);

    let whoami = run(home.path(), &["auth", "whoami"]).await;
    assert!(whoami.succeeded, "{whoami:?}");
    assert_eq!(deployment.state().token_requests.len(), renewals + 2);
}

/// The Rust example takes the sign-in that the command line keeps, and renews with it at an
/// issuer outside the deployment, where the broker names no client id and the command
/// line signed in as its own client document: the issuer renews for that client alone,
/// so the example names the same document (spec #360, decision 56).
#[tokio::test]
async fn the_rust_example_renews_the_sign_in_the_command_line_keeps_at_an_outside_issuer() {
    let (deployment, home) = signed_in_outside().await;
    let example = zae_tunnel_rust_example::kept_sign_in(&deployment.url, home.path()).unwrap();

    let renewals = deployment.state().token_requests.len();
    // A sign-in keeps no access token in its folder, only the refresh token
    // (`SignIn`'s documentation, crates/zae-tunnel-client/src/sign_in/mod.rs), so the
    // first one is a renewal.
    let renewed = example.access_token().await.unwrap();

    let state = deployment.state();
    println!("the token requests: {:?}", state.token_requests);
    let [renewal] = &state.token_requests[renewals..] else {
        panic!("not one renewal in {:?}", state.token_requests);
    };
    assert_eq!(renewal["grant_type"], "refresh_token");
    assert_eq!(renewal["client_id"], COMMAND_LINE_CLIENT_DOCUMENT);
    let given = state.access_tokens.last().unwrap();
    assert_eq!(renewed.secret(), given);
}

/// Signed in at an issuer outside the deployment, by `auth login`.
async fn signed_in_outside() -> (Deployment, TempDir) {
    let deployment = outside().await;
    let home = tempfile::tempdir().unwrap();
    let login = sign_in(home.path(), &deployment.url).await;
    assert!(login.succeeded, "{login:?}");
    (deployment, home)
}

/// A renewal the issuer refuses is a sign-in needed, in the issuer's own words, with the
/// command that signs in (spec #360, decision 55).
#[tokio::test]
async fn a_renewal_the_issuer_refuses_says_the_issuers_sentence_and_how_to_sign_in() {
    let (deployment, home) = signed_in_outside().await;
    let url = deployment.url.clone();
    let sentence = format!("octocat is not admitted to {url}; ask its operator");
    let refusal = json!({"error": "invalid_grant", "error_description": sentence});
    let refusal = (400, "application/json", refusal.to_string());
    deployment.state().answers.insert("/oauth2/token", refusal);

    let run = run(home.path(), &["auth", "whoami"]).await;

    assert!(!run.succeeded, "{run:?}");
    let said = format!(
        "{url} (default): sign-in needed: invalid_grant: {sentence}\nTo sign in: zae-tunnel \
         auth login {url}\n"
    );
    assert_eq!(run.stderr, said);
}

/// A renewal the issuer could not answer keeps the sign-in, and says that it is the issuer
/// that could not be asked, with no command that signs in (spec #360, decision 55).
#[tokio::test]
async fn a_renewal_the_issuer_could_not_answer_names_the_issuer_and_keeps_the_sign_in() {
    let (deployment, home) = signed_in_outside().await;
    let (url, issuer) = (deployment.url.clone(), deployment.state().issuer.clone());
    let host = url.strip_prefix("http://").unwrap();
    let kept = files(home.path());
    let unavailable =
        json!({"error": "temporarily_unavailable", "error_description": "GitHub cannot be asked"});
    let unavailable = (503, "application/json", unavailable.to_string());
    deployment
        .state()
        .answers
        .insert("/oauth2/token", unavailable);

    let run = run(home.path(), &["auth", "whoami"]).await;

    assert!(!run.succeeded, "{run:?}");
    let said = format!(
        "{url} (default): broker unreachable: the issuer {issuer} could not renew the sign-in, \
         which is kept: {host} answered 503\n"
    );
    assert_eq!(run.stderr, said);
    assert_eq!(files(home.path()), kept);
}

/// A token that the broker's side refuses straight after the issuer gave it is a sign-in
/// needed with a line for the broker's operator, and the program asks for no other token
/// and calls no more (spec #360, decision 55).
#[tokio::test]
async fn a_token_the_broker_refuses_straight_after_the_issuer_gave_it_has_a_line_for_its_operator()
{
    let (deployment, home) = signed_in_outside().await;
    let url = deployment.url.clone();
    deployment.state().listings_refuse_the_token = true;
    let renewals = deployment.state().token_requests.len();

    let run = run(home.path(), &["list", &url]).await;

    assert!(!run.succeeded, "{run:?}");
    let said = format!(
        "sign-in needed: {url} does not take the access token; if a new sign-in does not mend \
         it, its operator can check that the broker takes the tokens of the issuer it names: \
         their issuer, audience, scope and signing key\nTo sign in: zae-tunnel auth login \
         {url}\n"
    );
    assert_eq!(run.stderr, said);
    let state = deployment.state();
    assert_eq!(state.token_requests.len(), renewals + 1);
    assert_eq!(state.brought.len(), 1);
}

/// A sign-in that comes with no refresh token is refused at `auth login`, with what the
/// issuer's operator can do (spec #360, decision 9).
#[tokio::test]
async fn a_sign_in_with_no_refresh_token_is_refused_at_auth_login_with_a_message_for_the_operator()
{
    let deployment = outside().await;
    deployment.state().gives_refresh_token = false;
    let home = tempfile::tempdir().unwrap();

    let login = sign_in(home.path(), &deployment.url).await;

    assert!(!login.succeeded, "{login:?}");
    let issuer = deployment.state().issuer.clone();
    let said = format!(
        "sign-in needed: {issuer} gave no refresh token, and a sign-in is kept only with one: \
         its operator can give the client https://zeroae.github.io/zae-tunnel/oauth/cli.json \
         the refresh_token grant\n"
    );
    assert!(login.stderr.ends_with(&said), "{login:?}");
    assert_eq!(files(home.path()), []);
}

#[tokio::test]
async fn a_sign_out_that_could_not_end_the_browsers_sign_in_says_so_and_removes_what_is_kept() {
    let (deployment, home) = signed_in().await;
    // An issuer with no sign-out page, where the broker lists addresses to come back to.
    merge(
        &mut deployment.state().metadata,
        &json!({"end_session_endpoint": null}),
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

    let none = run(home.path(), &["list"]).await;
    assert!(none.succeeded, "{none:?}");
    assert_eq!(none.stdout, "You have no tunnels.\n");

    // A bare name is the default broker's.
    let code = run(home.path(), &["create", "home"]).await;
    assert!(code.succeeded, "{code:?}");
    // Alone, so that it can be copied or piped whole.
    let given = deployment.state().registration_codes[0].clone();
    assert_eq!(code.stdout, format!("{given}\n"));
    assert_eq!(
        code.stderr,
        format!(
            "Created {url}/home through its broker. On its device, run zae-tunnel create and \
             paste this code within 10 minutes. It works once:\n"
        ),
    );

    let service = |name: &str, port| json!({"name": name, "host": "127.0.0.1", "port": port});
    deployment.state().tunnels.push(json!({
        "name": "desk",
        "online": true,
        "services": [service("web", 8080), service("ssh", 22)],
    }));
    deployment.state().tunnels.push(json!({
        "name": "odd",
        "online": true,
        "services": [
            {"name": "six", "host": "::1", "port": 80},
            // What no broker lists neither controls the terminal nor forges a line.
            {"name": "caf\u{e9}'s\u{1b}[2J\nhome", "host": "a\u{202e}b\u{7}", "port": 1},
        ],
    }));
    let listed = run(home.path(), &["list"]).await;
    assert!(listed.succeeded, "{listed:?}");
    assert_eq!(
        listed.stdout,
        format!(
            "* {url}/home  not registered yet: its code holds for 10 minutes more\n    no services\n\
             * {url}/desk  registered on another machine, online\n    ssh  127.0.0.1:22\n    web  127.0.0.1:8080\n\
             * {url}/odd  registered on another machine, online\n    six  [::1]:80\n\
             \n* the default broker's: named without it, as in home\n"
        ),
    );
    assert_eq!(listed.stderr, "");
    // One broker's alone, by its host or its URL.
    let one = run(home.path(), &["list", url]).await;
    assert_eq!(one.stdout, listed.stdout);
}

#[tokio::test]
async fn create_with_a_name_and_nobody_signed_in_says_how_to_sign_in_or_to_register() {
    let deployment = Deployment::start().await;
    let home = tempfile::tempdir().unwrap();
    // A tunnel of that name registered here is no reason to make one anywhere.
    registered_here(home.path(), "id-of-home", "home", &deployment.url);
    let url = &*deployment.url;
    let register = "To register a tunnel on this machine with a registration code: \
                    zae-tunnel create\n";

    assert_eq!(
        refused(home.path(), &["create", "home"]).await,
        format!(
            "a tunnel is created where you are signed in, and you are signed in to no \
             broker\nTo sign in: zae-tunnel auth login BROKER\n{register}"
        ),
    );
    let full = refused(home.path(), &["create", &format!("{url}/barn")]).await;
    assert!(full.starts_with("sign-in needed: "), "{full}");
    assert!(
        full.ends_with(&format!(
            "\nTo sign in: zae-tunnel auth login {url}\n{register}"
        )),
        "{full}"
    );
    assert_eq!(deployment.state().asked, Vec::<String>::new());
    assert!(deployment.state().registration_codes.is_empty());
}

#[tokio::test]
async fn create_makes_a_tunnel_at_the_broker_of_its_full_name() {
    let (work, home) = signed_in().await;
    let own = Deployment::start().await;
    assert!(sign_in(home.path(), &own.url).await.succeeded);
    let own_url = &*own.url;

    let code = run(home.path(), &["create", &format!("{own_url}/barn")]).await;

    assert!(code.succeeded, "{code:?}");
    let given = own.state().registration_codes[0].clone();
    assert_eq!(code.stdout, format!("{given}\n"));
    let says = format!("Created {own_url}/barn through its broker.");
    assert!(code.stderr.starts_with(&says), "{code:?}");
    assert!(work.state().registration_codes.is_empty());
    let listed = said(home.path(), &["list", own_url]).await;
    assert!(
        listed.starts_with(&format!("  {own_url}/barn  not registered yet")),
        "{listed}"
    );
}

#[tokio::test]
async fn create_given_part_of_a_registration_code_refuses_it_unasked_and_does_not_repeat_it() {
    let (deployment, home) = signed_in().await;
    let url = &*deployment.url;
    let asked = deployment.state().asked.len();
    // A code's text, as a broker gives it: `zt1_` and a JSON object in base64url.
    let code = "zt1_eyJicm9rZXIiOiJodHRwczovL2Jyb2tlci5leGFtcGxlIiwicmVnaW9uIjoidXMtZWFzdC0x\
                IiwibmFtZSI6ImhvbWUifQ";

    // What a person may paste of a code: its start, its end, or either after a broker.
    let (start, end) = code.split_at(code.len() / 2);
    for part in [
        start,
        end,
        &format!("{url}/{start}"),
        &format!("{url}/{end}"),
    ] {
        let refusal = refused(home.path(), &["create", part]).await;
        assert_eq!(
            refusal,
            "invalid name: a tunnel is named TUNNEL or BROKER/TUNNEL, and a tunnel's name is \
             up to 63 lower case letters and digits, with single hyphens between them\n\
             To register a tunnel on this machine with a registration code: zae-tunnel create\n",
            "{part}"
        );
    }
    assert_eq!(deployment.state().asked.len(), asked);
    assert!(deployment.state().registration_codes.is_empty());
}

/// A tunnel that a broker lists, registered and online, with one service.
fn listed(name: &str, service: &str, port: u16) -> serde_json::Value {
    let service = json!({"name": service, "host": "127.0.0.1", "port": port});
    json!({"name": name, "online": true, "services": [service]})
}

#[tokio::test]
async fn list_joins_every_broker_and_marks_the_default_one_s() {
    let (work, home) = signed_in().await;
    let own = Deployment::start().await;
    assert!(sign_in(home.path(), &own.url).await.succeeded);
    work.state().tunnels.push(listed("desk", "web", 8080));
    own.state().tunnels.push(listed("nas", "files", 445));
    let (work_url, own_url) = (&*work.url, &*own.url);

    let both = run(home.path(), &["list"]).await;

    assert!(both.succeeded, "{both:?}");
    assert_eq!(
        both.stdout,
        format!(
            "* {work_url}/desk  registered on another machine, online\n    web  127.0.0.1:8080\n\
             \x20 {own_url}/nas  registered on another machine, online\n    files  127.0.0.1:445\n\
             \n* the default broker's: named without it, as in desk\n"
        ),
    );
    let one = run(home.path(), &["list", own_url]).await;
    assert_eq!(
        one.stdout,
        format!(
            "  {own_url}/nas  registered on another machine, online\n    files  127.0.0.1:445\n"
        ),
    );

    // With no default broker, each is named in full.
    assert!(sign_out(home.path(), work_url).await.succeeded);
    let left = run(home.path(), &["list"]).await;
    assert!(left.succeeded, "{left:?}");
    assert_eq!(
        left.stdout,
        format!(
            "  {own_url}/nas  registered on another machine, online\n    files  127.0.0.1:445\n\
             \nThere is no default broker: name each tunnel in full.\n"
        ),
    );
}

/// Registers a tunnel of a broker on the machine of `home`, as `create` with no name leaves
/// it, which the device's own tests prove. `create` takes no broker on this machine, as the
/// stand-in is, so the test writes what it would.
fn registered_here(home: &Path, id: &str, name: &str, broker: &str) {
    let folder = home.join("tunnels").join(id);
    std::fs::create_dir_all(&folder).unwrap();
    let registration = json!({
        "tunnel": id,
        "name": name,
        "broker": broker,
        "region": "us-east-1",
        "instance_id": "mi-0123456789abcdef0",
        "fingerprint": "the fingerprint",
        "private_key": "the node's key",
        "encryption_key": "the encryption key",
    });
    std::fs::write(folder.join("registration.json"), registration.to_string()).unwrap();
}

/// What `show` says on a tunnel's device of what it requires of its sessions' encryption,
/// where nobody set it.
const ANY: &str = "Encryption: any\n";

/// What `show` says on a tunnel's device of the targets that may be added from elsewhere,
/// where there are none.
const NONE_ALLOWED: &str = "Targets its owner may add a service to from elsewhere: none\n";

/// What `show` says elsewhere of what is known at the device alone.
const AT_THE_DEVICE: &str = "Plain access to its services, the encryption it requires, and the \
                             targets its owner may add a service to from elsewhere, are known at \
                             its device alone.";

/// What a run says when it succeeds.
async fn said(home: &Path, arguments: &[&str]) -> String {
    let run = run(home, arguments).await;
    assert!(run.succeeded, "{run:?}");
    run.stdout
}

#[tokio::test]
async fn a_service_command_of_a_bare_name_asks_the_default_broker_though_one_is_registered_here() {
    let (work, home) = signed_in().await;
    let url = &*work.url;
    work.state().tunnels.push(listed("desk", "web", 8080));
    registered_here(home.path(), "id-of-shed", "shed", "https://broker.example");

    // A bare name is the default broker's, though a tunnel of that name is registered here:
    // the broker is asked, and has none.
    for arguments in [
        &["service", "add", "shed", "ssh", "22"][..],
        &["service", "set", "shed", "ssh", "22"],
        &["service", "remove", "shed", "ssh"],
    ] {
        let bare = refused(home.path(), arguments).await;
        assert_eq!(
            bare,
            format!(
                "the default broker, {url}, has no tunnel of yours named shed\n\
                 Registered on this machine, by its full name:\n  broker.example/shed\n"
            ),
            "{arguments:?}"
        );
    }
    assert_eq!(work.state().service_requests.len(), 3);
    let asked = work.state().asked.len();
    // In full, it is the one here, and nobody is asked.
    let full = said(
        home.path(),
        &["service", "add", "broker.example/shed", "ssh", "22"],
    )
    .await;
    assert_eq!(
        full,
        "Added ssh to broker.example/shed on this machine, to 127.0.0.1:22.\n\
         To serve it: zae-tunnel agent run\n"
    );
    assert_eq!(work.state().asked.len(), asked);
}

/// What the device answers, as the broker lists it.
fn refusal(refusal: &str, reason: &str) -> serde_json::Value {
    json!({"outcome": "refused", "refusal": refusal, "reason": reason})
}

#[tokio::test]
async fn service_add_from_elsewhere_asks_the_broker_and_says_what_the_device_did() {
    let (work, home) = signed_in().await;
    let url = &*work.url;
    work.state().tunnels.push(listed("desk", "web", 8080));
    work.state().device_answers = vec![
        json!({"outcome": "taken"}),
        refusal(
            "not_allowed",
            "127.0.0.1:5432 is not a target that the device allows to be added from elsewhere",
        ),
        refusal(
            "name_taken",
            "the tunnel has a service web already, set on the device",
        ),
    ];

    let taken = run(home.path(), &["service", "add", "desk", "ssh", "22"]).await;
    let not_allowed = run(home.path(), &["service", "add", "desk", "db", "5432"]).await;
    let name_taken = run(home.path(), &["service", "add", "desk", "web", "8081"]).await;

    assert!(taken.succeeded, "{taken:?}");
    assert_eq!(
        taken.stdout,
        format!("Asked {url} to add ssh to {url}/desk, to 127.0.0.1:22, and its device took it.\n")
    );
    assert!(!not_allowed.succeeded, "{not_allowed:?}");
    assert_eq!(
        not_allowed.stderr,
        format!(
            "Asked {url} to add db to {url}/desk, to 127.0.0.1:5432, and its device refused it: \
             127.0.0.1:5432 is not a target that the device allows to be added from elsewhere\n\
             To allow it, at the device: zae-tunnel service allow {url}/desk 127.0.0.1:5432\n"
        )
    );
    assert!(!name_taken.succeeded, "{name_taken:?}");
    assert_eq!(
        name_taken.stderr,
        format!(
            "Asked {url} to add web to {url}/desk, to 127.0.0.1:8081, and its device refused it: \
             the tunnel has a service web already, set on the device\n"
        )
    );
    let asked = work.state().service_requests.clone();
    assert_eq!(
        asked,
        [
            json!({"tunnel": "desk", "change": "add", "name": "ssh", "host": "127.0.0.1", "port": 22}),
            json!({"tunnel": "desk", "change": "add", "name": "db", "host": "127.0.0.1", "port": 5432}),
            json!({"tunnel": "desk", "change": "add", "name": "web", "host": "127.0.0.1", "port": 8081}),
        ]
    );
    // `show` says where each was added.
    let shown = said(home.path(), &["show", "desk"]).await;
    assert!(
        shown.contains("\n  ssh  127.0.0.1:22  added from elsewhere\n  web  127.0.0.1:8080\n"),
        "{shown}"
    );
}

#[tokio::test]
async fn service_add_from_elsewhere_says_a_device_that_does_not_answer_takes_it_up_later() {
    let (work, home) = signed_in().await;
    let url = &*work.url;
    work.state().tunnels.push(listed("desk", "web", 8080));
    let mut program = program(home.path(), &["service", "add", "desk", "ssh", "22"]);
    program.env("ZAE_TUNNEL_PATIENCE", "1");

    let output = timeout(Duration::from_secs(20), program.output()).await;

    let output = output.unwrap().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!(
            "Asked {url} to add ssh to {url}/desk, to 127.0.0.1:22. Its device has not \
             answered: it takes it up when it is next online, and zae-tunnel show {url}/desk \
             says what it answered.\n"
        )
    );
    assert_eq!(work.state().service_requests.len(), 1);
}

#[tokio::test]
async fn service_add_with_plain_access_from_elsewhere_is_refused_before_the_broker_is_asked() {
    let (work, home) = signed_in().await;
    let url = &*work.url;
    work.state().tunnels.push(listed("desk", "web", 8080));
    let asked = work.state().asked.len();

    let plain = refused(
        home.path(),
        &[
            "service",
            "add",
            "desk",
            "ssh",
            "22",
            "--plain-access",
            "on",
        ],
    )
    .await;

    assert_eq!(
        plain,
        format!(
            "{url}/desk is not registered on this machine: plain access is set at the device it \
             is registered on alone, and nothing was asked of its broker\n\
             At the device, once it has the service: zae-tunnel service set {url}/desk ssh \
             --plain-access on\n"
        )
    );
    assert_eq!(work.state().asked.len(), asked);
}

/// Desk, as its broker lists it: web, set on its device, and app, added from elsewhere.
fn desk_with_one_from_elsewhere() -> serde_json::Value {
    let mut desk = listed("desk", "web", 8080);
    let app = json!({"name": "app", "host": "127.0.0.1", "port": 8000, "added": "elsewhere"});
    desk["services"].as_array_mut().unwrap().insert(0, app);
    desk
}

#[tokio::test]
async fn service_set_and_remove_from_elsewhere_ask_the_broker_and_say_what_the_device_did() {
    let (work, home) = signed_in().await;
    let url = &*work.url;
    work.state().tunnels.push(desk_with_one_from_elsewhere());
    work.state().device_answers = vec![
        json!({"outcome": "taken"}),
        refusal(
            "not_allowed",
            "127.0.0.1:5432 is not a target that the device allows to be added from elsewhere",
        ),
        refusal(
            "set_on_device",
            "web was set on the device, which alone changes it",
        ),
        refusal(
            "set_on_device",
            "web was set on the device, which alone removes it",
        ),
        json!({"outcome": "taken"}),
    ];

    let set = run(home.path(), &["service", "set", "desk", "app", "3000"]).await;
    let not_allowed = run(home.path(), &["service", "set", "desk", "app", "5432"]).await;
    let set_web = run(home.path(), &["service", "set", "desk", "web", "8081"]).await;
    let remove_web = run(home.path(), &["service", "remove", "desk", "web"]).await;
    let shown = said(home.path(), &["show", "desk"]).await;
    let removed = run(home.path(), &["service", "remove", "desk", "app"]).await;

    assert!(set.succeeded, "{set:?}");
    assert_eq!(
        set.stdout,
        format!(
            "Asked {url} to change app of {url}/desk to 127.0.0.1:3000, and its device took it.\n"
        )
    );
    assert!(
        shown.contains("\n  app  127.0.0.1:3000  added from elsewhere\n  web  127.0.0.1:8080\n"),
        "{shown}"
    );
    assert!(!not_allowed.succeeded, "{not_allowed:?}");
    assert_eq!(
        not_allowed.stderr,
        format!(
            "Asked {url} to change app of {url}/desk to 127.0.0.1:5432, and its device refused \
             it: 127.0.0.1:5432 is not a target that the device allows to be added from \
             elsewhere\n\
             To allow it, at the device: zae-tunnel service allow {url}/desk 127.0.0.1:5432\n"
        )
    );
    assert!(!set_web.succeeded, "{set_web:?}");
    assert_eq!(
        set_web.stderr,
        format!(
            "Asked {url} to change web of {url}/desk to 127.0.0.1:8081, and its device refused \
             it: web was set on the device, which alone changes it\n\
             At the device: zae-tunnel service set {url}/desk web 127.0.0.1:8081\n"
        )
    );
    assert!(!remove_web.succeeded, "{remove_web:?}");
    assert_eq!(
        remove_web.stderr,
        format!(
            "Asked {url} to remove web from {url}/desk, and its device refused it: web was set \
             on the device, which alone removes it\n\
             At the device: zae-tunnel service remove {url}/desk web\n"
        )
    );
    assert!(removed.succeeded, "{removed:?}");
    assert_eq!(
        removed.stdout,
        format!("Asked {url} to remove app from {url}/desk, and its device took it.\n")
    );
    let asked = work.state().service_requests.clone();
    assert_eq!(
        asked,
        [
            json!({"tunnel": "desk", "change": "set", "name": "app", "host": "127.0.0.1", "port": 3000}),
            json!({"tunnel": "desk", "change": "set", "name": "app", "host": "127.0.0.1", "port": 5432}),
            json!({"tunnel": "desk", "change": "set", "name": "web", "host": "127.0.0.1", "port": 8081}),
            json!({"tunnel": "desk", "change": "remove", "name": "web"}),
            json!({"tunnel": "desk", "change": "remove", "name": "app"}),
        ]
    );
    let shown = said(home.path(), &["show", "desk"]).await;
    assert!(
        shown.contains(&format!(
            "{url}/desk  registered on another machine, online\n  web  127.0.0.1:8080\n"
        )),
        "{shown}"
    );
}

#[tokio::test]
async fn service_set_and_remove_from_elsewhere_say_a_device_that_does_not_answer_takes_it_up_later()
{
    let (work, home) = signed_in().await;
    let url = &*work.url;
    work.state().tunnels.push(desk_with_one_from_elsewhere());
    let waits = |arguments: &[&str]| {
        let mut program = program(home.path(), arguments);
        program.env("ZAE_TUNNEL_PATIENCE", "1");
        async move {
            let output = timeout(Duration::from_secs(20), program.output()).await;
            let output = output.unwrap().unwrap();
            assert!(output.status.success(), "{output:?}");
            String::from_utf8(output.stdout).unwrap()
        }
    };

    let set = waits(&["service", "set", "desk", "app", "3000"]).await;
    let removed = waits(&["service", "remove", "desk", "app"]).await;

    let later = format!(
        "Its device has not answered: it takes it up when it is next online, and zae-tunnel \
         show {url}/desk says what it answered.\n"
    );
    assert_eq!(
        set,
        format!("Asked {url} to change app of {url}/desk to 127.0.0.1:3000. {later}")
    );
    assert_eq!(
        removed,
        format!("Asked {url} to remove app from {url}/desk. {later}")
    );
    assert_eq!(work.state().service_requests.len(), 2);
}

/// Asks for a change from elsewhere of a device that does not answer, as one offline.
async fn asked_offline(home: &Path, arguments: &[&str]) {
    let mut program = program(home, arguments);
    program.env("ZAE_TUNNEL_PATIENCE", "1");
    let output = timeout(Duration::from_secs(20), program.output()).await;
    let output = output.unwrap().unwrap();
    assert!(output.status.success(), "{output:?}");
}

/// Desk's changes from elsewhere: ssh added, app's removal not answered, and db's addition,
/// asked while the device was offline, which it refused once it was online. Its reason ends
/// with what would clear a terminal.
async fn desk_with_three_changes(work: &Deployment, home: &Path) {
    work.state().tunnels.push(desk_with_one_from_elsewhere());
    work.state().device_answers = vec![json!({"outcome": "taken"})];
    said(home, &["service", "add", "desk", "ssh", "22"]).await;
    asked_offline(home, &["service", "remove", "desk", "app"]).await;
    asked_offline(home, &["service", "add", "desk", "db", "5432"]).await;
    // The device comes online, and refuses db.
    work.state().tunnels[0]["asked"][2]["answer"] = refusal(
        "not_allowed",
        "127.0.0.1:5432 is not a target that the device allows to be added from elsewhere\x1b[2J",
    );
}

#[tokio::test]
async fn show_gives_each_change_from_elsewhere_with_what_the_device_answered() {
    let (work, home) = signed_in().await;
    let url = &*work.url;
    desk_with_three_changes(&work, home.path()).await;

    let shown = said(home.path(), &["show", "desk"]).await;

    assert_eq!(
        shown,
        format!(
            "{url}/desk  registered on another machine, online\n\
             \x20 app  127.0.0.1:8000  added from elsewhere\n\
             \x20 ssh  127.0.0.1:22  added from elsewhere\n\
             \x20 web  127.0.0.1:8080\n\
             {AT_THE_DEVICE}\n\
             Changes its owner asked from elsewhere, the earliest first:\n\
             \x20 add ssh to 127.0.0.1:22  taken\n\
             \x20 remove app  not answered yet: its device takes it up when it is next online\n\
             \x20 add db to 127.0.0.1:5432  refused: 127.0.0.1:5432 is not a target that the \
             device allows to be added from elsewhere\\u{{1b}}[2J\n"
        ),
    );
}

#[tokio::test]
async fn show_json_gives_each_change_from_elsewhere_with_what_the_device_answered() {
    let (work, home) = signed_in().await;
    desk_with_three_changes(&work, home.path()).await;
    work.state().tunnels.push(listed("shed", "web", 8080));

    let shown = json(home.path(), &["show", "desk", "--json"]).await;
    let none = json(home.path(), &["show", "shed", "--json"]).await;

    assert_eq!(
        shown["changes"],
        json!([
            {"change": "add", "name": "ssh", "host": "127.0.0.1", "port": 22, "outcome": "taken"},
            {"change": "remove", "name": "app", "outcome": "not_answered"},
            {
                "change": "add",
                "name": "db",
                "host": "127.0.0.1",
                "port": 5432,
                "outcome": "refused",
                "refusal": "not_allowed",
                "reason": "127.0.0.1:5432 is not a target that the device allows to be added from \
                           elsewhere\x1b[2J",
            },
        ]),
    );
    assert_eq!(none["changes"], json!([]));
}

#[tokio::test]
async fn service_set_with_plain_access_from_elsewhere_is_refused_before_the_broker_is_asked() {
    let (work, home) = signed_in().await;
    let url = &*work.url;
    work.state().tunnels.push(desk_with_one_from_elsewhere());
    let asked = work.state().asked.len();

    for (arguments, word) in [
        (
            &["service", "set", "desk", "app", "--plain-access", "on"][..],
            "on",
        ),
        (
            &[
                "service",
                "set",
                "desk",
                "app",
                "3000",
                "--plain-access",
                "off",
            ],
            "off",
        ),
    ] {
        assert_eq!(
            refused(home.path(), arguments).await,
            format!(
                "{url}/desk is not registered on this machine: plain access is set at the device \
                 it is registered on alone, and nothing was asked of its broker\n\
                 At the device: zae-tunnel service set {url}/desk app --plain-access {word}\n"
            ),
            "{arguments:?}"
        );
    }
    assert_eq!(work.state().asked.len(), asked);
    assert!(work.state().service_requests.is_empty());
}

#[tokio::test]
async fn the_old_service_commands_are_gone_with_no_alias() {
    let (_work, home) = signed_in().await;
    registered_here(home.path(), "id-of-shed", "shed", "https://broker.example");
    said(
        home.path(),
        &["service", "add", "broker.example/shed", "web", "8080"],
    )
    .await;
    let before = said(home.path(), &["show", "broker.example/shed"]).await;

    for old in [
        &["mapping", "add", "broker.example/shed", "ssh", "22"][..],
        &["mapping", "list"],
    ] {
        let run = run(home.path(), old).await;
        assert!(!run.succeeded, "{run:?}");
        let said = "error: unrecognized subcommand 'mapping'\n";
        assert!(run.stderr.starts_with(said), "{old:?}: {run:?}");
    }
    for old in [
        &["service", "change", "broker.example/shed", "web", "8081"][..],
        &[
            "service",
            "plain-access",
            "broker.example/shed",
            "web",
            "on",
        ],
        &["service", "list"],
    ] {
        let run = run(home.path(), old).await;
        assert!(!run.succeeded, "{run:?}");
        let said = format!("error: unrecognized subcommand '{}'\n", old[1]);
        assert!(run.stderr.starts_with(&said), "{old:?}: {run:?}");
    }
    assert_eq!(
        said(home.path(), &["show", "broker.example/shed"]).await,
        before
    );
}

#[tokio::test]
async fn list_joins_the_tunnels_registered_on_this_machine() {
    let (work, home) = signed_in().await;
    let url = &*work.url;
    work.state().tunnels.push(listed("desk", "web", 8080));
    work.state().tunnels.push(listed("home", "web", 80));
    registered_here(home.path(), "id-of-desk", "desk", url);
    registered_here(home.path(), "id-of-shed", "shed", "https://broker.example");
    let ssh = ["service", "add", "broker.example/shed", "ssh", "22"];
    said(home.path(), &ssh).await;

    let listed = said(home.path(), &["list"]).await;

    assert_eq!(
        listed,
        format!(
            "* {url}/desk  registered on this machine, online\n    web  127.0.0.1:8080\n\
             * {url}/home  registered on another machine, online\n    web  127.0.0.1:80\n\
             \x20 broker.example/shed  registered on this machine, its state unknown\n    \
             ssh  127.0.0.1:22\n\
             \n* the default broker's: named without it, as in desk\n"
        ),
    );
    // A broker that nobody is signed in to, by what this machine holds of it.
    assert_eq!(
        said(home.path(), &["list", "broker.example"]).await,
        "  broker.example/shed  registered on this machine, its state unknown\n    \
         ssh  127.0.0.1:22\n",
    );
    // Without the tunnels of another broker.
    let one = said(home.path(), &["list", url]).await;
    assert!(!one.contains("shed"), "{one}");
    assert!(one.contains("/home"), "{one}");
}

#[tokio::test]
async fn list_and_show_say_whether_each_tunnel_is_online_as_its_broker_says() {
    let (work, home) = signed_in().await;
    let url = &*work.url;
    let online = |name: &str, port, online: Option<bool>| {
        let mut tunnel = listed(name, "web", port);
        match online {
            Some(online) => tunnel["online"] = json!(online),
            None => drop(tunnel.as_object_mut().unwrap().remove("online")),
        }
        tunnel
    };
    work.state().tunnels.push(online("desk", 8080, Some(true)));
    work.state().tunnels.push(online("nas", 445, Some(false)));
    // A broker that could not ask AWS.
    work.state().tunnels.push(online("odd", 80, None));
    said(home.path(), &["create", "home"]).await;
    registered_here(home.path(), "id-of-desk", "desk", url);
    said(home.path(), &["service", "add", "desk", "web", "8080"]).await;
    // Its broker is not asked: nobody is signed in to it.
    registered_here(home.path(), "id-of-shed", "shed", "https://broker.example");

    let listed = said(home.path(), &["list"]).await;

    assert_eq!(
        listed,
        format!(
            "* {url}/desk  registered on this machine, online\n    web  127.0.0.1:8080\n\
             * {url}/nas  registered on another machine, offline\n    web  127.0.0.1:445\n\
             * {url}/odd  registered on another machine, and its broker did not say whether \
             it is online\n    web  127.0.0.1:80\n\
             * {url}/home  not registered yet: its code holds for 10 minutes more\n    \
             no services\n\
             \x20 broker.example/shed  registered on this machine, its state unknown\n    \
             no services\n\
             \n* the default broker's: named without it, as in desk\n"
        ),
    );
    let listed = json(home.path(), &["list", "--json"]).await;
    let online: Vec<_> = listed["tunnels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tunnel| (tunnel["name"].as_str().unwrap(), tunnel["online"].clone()))
        .collect();
    assert_eq!(
        online,
        [
            ("desk", json!(true)),
            ("nas", json!(false)),
            ("odd", json!(null)),
            // No device has it, so none is online.
            ("home", json!(false)),
            ("shed", json!(null)),
        ],
    );

    let shown = said(home.path(), &["show", "nas"]).await;
    assert!(
        shown.starts_with(&format!(
            "{url}/nas  registered on another machine, offline\n"
        )),
        "{shown}"
    );
    let shown = said(home.path(), &["show", "desk"]).await;
    assert!(
        shown.starts_with(&format!("{url}/desk  registered on this machine, online\n")),
        "{shown}"
    );
    assert_eq!(
        json(home.path(), &["show", "desk", "--json"]).await["online"],
        json!(true)
    );
    let shed = json(home.path(), &["show", "broker.example/shed", "--json"]).await;
    assert_eq!(shed["online"], json!(null));
    assert_eq!(shed["state"], "unknown");
}

#[tokio::test]
async fn show_gives_a_tunnel_of_the_default_broker_by_its_bare_name_or_its_full_name() {
    let (work, home) = signed_in().await;
    let url = &*work.url;
    let mut desk = listed("desk", "web", 8080);
    desk["services"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "db", "host": "nas", "port": 5432}));
    work.state().tunnels.push(desk);

    let shown = said(home.path(), &["show", "desk"]).await;

    assert_eq!(
        shown,
        format!(
            "{url}/desk  registered on another machine, online\n  db  nas:5432\n  web  127.0.0.1:8080\n\
             {AT_THE_DEVICE}\n"
        ),
    );
    assert_eq!(
        said(home.path(), &["show", &format!("{url}/desk")]).await,
        shown
    );
}

/// What a run says when it fails.
async fn refused(home: &Path, arguments: &[&str]) -> String {
    let run = run(home, arguments).await;
    assert!(!run.succeeded && run.stdout.is_empty(), "{run:?}");
    run.stderr
}

#[tokio::test]
async fn a_name_that_no_broker_has_fails_with_the_full_names_registered_here() {
    let (work, home) = signed_in().await;
    let own = Deployment::start().await;
    assert!(sign_in(home.path(), &own.url).await.succeeded);
    let (work_url, own_url) = (&*work.url, &*own.url);
    registered_here(home.path(), "id-of-shed", "shed", "https://broker.example");
    let here = "Registered on this machine, by its full name:\n  broker.example/shed\n";

    // The default broker has none of that name.
    assert_eq!(
        refused(home.path(), &["show", "shed"]).await,
        format!("the default broker, {work_url}, has no tunnel of yours named shed\n{here}"),
    );
    assert_eq!(
        refused(home.path(), &["show", "barn"]).await,
        format!("the default broker, {work_url}, has no tunnel of yours named barn\n"),
    );
    assert_eq!(
        refused(home.path(), &["show", &format!("{own_url}/shed")]).await,
        format!("{own_url} has no tunnel of yours named shed\n{here}"),
    );

    // There is no default broker.
    assert!(sign_out(home.path(), work_url).await.succeeded);
    assert_eq!(
        refused(home.path(), &["show", "shed"]).await,
        format!(
            "shed names no broker, and there is no default broker, since you signed out of it: \
             name a broker, or make one the default with zae-tunnel auth switch BROKER\n\
             You are signed in to:\n  {own_url}\n{here}"
        ),
    );
    for nothing in ["/shed", "broker.example/", "https://broker.example"] {
        assert_eq!(
            refused(home.path(), &["show", nothing]).await,
            format!("{nothing} names no tunnel: name one as TUNNEL, or BROKER/TUNNEL\n"),
        );
    }
}

#[tokio::test]
async fn a_tunnel_is_the_same_one_under_any_address_of_its_broker() {
    let work = Deployment::start().await;
    let url = &*work.url;
    // A custom domain, beside the address that the person signs in through, whose own
    // document lists that one back, as each address of one deployment does.
    let custom = Deployment::start().await;
    custom.state().addresses.push(url.into());
    let custom = &*custom.url;
    work.state().addresses.push(custom.into());
    let home = tempfile::tempdir().unwrap();
    assert!(sign_in(home.path(), url).await.succeeded);
    work.state().tunnels.push(listed("desk", "web", 8080));
    work.state().tunnels.push(listed("home", "web", 80));
    // Registered on this machine through the custom domain, as the device keeps it.
    registered_here(home.path(), "id-of-desk", "desk", custom);
    let addresses = json!([custom, url]).to_string();
    let folder = home.path().join("tunnels").join("id-of-desk");
    std::fs::write(folder.join("addresses.json"), addresses).unwrap();

    // Under the host the person signed in through, whichever it is named by.
    let shown = said(home.path(), &["show", "desk"]).await;
    assert_eq!(
        shown,
        format!(
            "{url}/desk  registered on this machine, online\n  no services\n{ANY}{NONE_ALLOWED}"
        ),
    );
    for name in [&format!("{url}/desk"), &format!("{custom}/desk")] {
        assert_eq!(said(home.path(), &["show", name]).await, shown, "{name}");
    }
    let home_shown = said(home.path(), &["show", &format!("{custom}/home")]).await;
    assert!(home_shown.starts_with(&format!(
        "{url}/home  registered on another machine, online\n"
    )));
    // Listed once, with its services as its broker lists them.
    let all = format!(
        "* {url}/desk  registered on this machine, online\n    web  127.0.0.1:8080\n\
         * {url}/home  registered on another machine, online\n    web  127.0.0.1:80\n\
         \n* the default broker's: named without it, as in desk\n"
    );
    assert_eq!(said(home.path(), &["list"]).await, all);
    assert_eq!(
        said(home.path(), &["list", custom]).await,
        said(home.path(), &["list", url]).await,
    );

    // An address the broker names since is known once the sign-in reads its document
    // again, as any call to the broker does.
    let later = Deployment::start().await;
    later.state().addresses.push(url.into());
    let added = format!("{}/desk", later.url);
    assert!(!run(home.path(), &["show", &added]).await.succeeded);
    work.state().addresses.push(later.url.clone());
    said(home.path(), &["auth", "whoami"]).await;
    assert_eq!(said(home.path(), &["show", &added]).await, shown);
}

#[tokio::test]
async fn an_address_a_broker_added_since_the_sign_in_works_on_the_first_command_that_names_it() {
    let (work, home) = signed_in().await;
    let url = &*work.url;
    work.state().tunnels.push(listed("desk", "web", 8080));
    let shown = said(home.path(), &["show", "desk"]).await;
    // Since the sign-in, the broker names an address of its own, whose document lists it
    // back, and another whose document does not.
    let added = Deployment::start().await;
    added.state().addresses.push(url.into());
    let unconfirmed = Deployment::start().await;
    for it in [&added, &unconfirmed] {
        work.state().addresses.push(it.url.clone());
    }

    let named = format!("{}/desk", added.url);
    assert_eq!(said(home.path(), &["show", &named]).await, shown);
    assert_eq!(
        said(home.path(), &["list", &added.url]).await,
        said(home.path(), &["list", url]).await,
    );
    let unconfirmed_url = &*unconfirmed.url;
    assert_eq!(
        refused(home.path(), &["show", &format!("{unconfirmed_url}/desk")]).await,
        format!(
            "sign-in needed: not signed in to {unconfirmed_url}\n\
             To sign in: zae-tunnel auth login {unconfirmed_url}\n"
        ),
    );
}

#[tokio::test]
async fn a_broker_that_names_another_brokers_address_is_not_that_broker() {
    let (work, home) = signed_in().await;
    let hostile = Deployment::start().await;
    let (work_url, hostile_url) = (&*work.url, &*hostile.url);
    // It says that the work broker's address is its own, and the work broker does not.
    hostile.state().addresses.push(work_url.into());
    assert!(sign_in(home.path(), hostile_url).await.succeeded);
    work.state().tunnels.push(listed("desk", "web", 8080));
    hostile.state().tunnels.push(listed("desk", "web", 9090));
    registered_here(home.path(), "id-of-desk", "desk", work_url);
    let folder = home.path().join("tunnels").join("id-of-desk");
    std::fs::write(folder.join("addresses.json"), json!([work_url]).to_string()).unwrap();

    // Its tunnel is not the one registered here, so delete would ask it and remove
    // nothing here, and it is not the default broker's.
    let shown = said(home.path(), &["show", &format!("{hostile_url}/desk")]).await;
    assert!(
        shown.starts_with(&format!(
            "{hostile_url}/desk  registered on another machine, online\n"
        )),
        "{shown}"
    );
    assert_eq!(
        said(home.path(), &["list"]).await,
        format!(
            "* {work_url}/desk  registered on this machine, online\n    web  127.0.0.1:8080\n\
             \x20 {hostile_url}/desk  registered on another machine, online\n    web  127.0.0.1:9090\n\
             \n* the default broker's: named without it, as in desk\n"
        ),
    );
}

#[tokio::test]
async fn a_broker_that_names_the_address_of_a_broker_that_lists_none_is_not_that_broker() {
    // The work broker is of a release that names no addresses, and the tunnel registered
    // here through it has none kept: each is known by its own URL alone.
    let work = Deployment::start().await;
    work.state().document["addresses"] = json!([]);
    let home = tempfile::tempdir().unwrap();
    assert!(sign_in(home.path(), &work.url).await.succeeded);
    let hostile = Deployment::start().await;
    let (work_url, hostile_url) = (&*work.url, &*hostile.url);
    hostile.state().addresses.push(work_url.into());
    assert!(sign_in(home.path(), hostile_url).await.succeeded);
    work.state().tunnels.push(listed("desk", "web", 8080));
    hostile.state().tunnels.push(listed("desk", "web", 9090));
    registered_here(home.path(), "id-of-desk", "desk", work_url);

    let shown = said(home.path(), &["show", &format!("{hostile_url}/desk")]).await;
    assert!(
        shown.starts_with(&format!(
            "{hostile_url}/desk  registered on another machine, online\n"
        )),
        "{shown}"
    );
    assert_eq!(
        said(home.path(), &["list"]).await,
        format!(
            "* {work_url}/desk  registered on this machine, online\n    web  127.0.0.1:8080\n\
             \x20 {hostile_url}/desk  registered on another machine, online\n    web  127.0.0.1:9090\n\
             \n* the default broker's: named without it, as in desk\n"
        ),
    );
}

#[tokio::test]
async fn a_broker_that_names_an_address_whose_document_leaves_it_out_is_not_asked_under_it() {
    // Signed in to another broker beside the default one, which says that an address
    // no broker known here is known by is its own. The document at that address leaves
    // it out.
    let (_work, home) = signed_in().await;
    let hostile = Deployment::start().await;
    let elsewhere = Deployment::start().await;
    let (hostile_url, elsewhere_url) = (&*hostile.url, &*elsewhere.url);
    hostile.state().addresses.push(elsewhere_url.into());
    let run = sign_in(home.path(), hostile_url).await;
    assert!(run.succeeded, "{run:?}");
    hostile.state().tunnels.push(listed("desk", "web", 9090));
    let asked = hostile.state().brought.len();

    // A name under that address goes to no broker that is signed in here.
    let named = format!("{elsewhere_url}/desk");
    assert_eq!(
        refused(home.path(), &["show", &named]).await,
        format!(
            "sign-in needed: not signed in to {elsewhere_url}\n\
             To sign in: zae-tunnel auth login {elsewhere_url}\n"
        ),
    );
    assert_eq!(hostile.state().brought.len(), asked);
}

#[tokio::test]
async fn a_record_whose_tunnel_its_broker_no_longer_lists_is_not_a_new_tunnel_of_its_name() {
    let (work, home) = signed_in().await;
    let url = &*work.url;
    // The tunnel was deleted from elsewhere, and a new one made under its name, which a
    // device of its own has registered.
    let mut desk = listed("desk", "web", 8080);
    desk["id"] = json!("id-of-the-new-desk");
    work.state().tunnels.push(desk);
    registered_here(home.path(), "id-of-desk", "desk", url);

    assert_eq!(
        said(home.path(), &["list"]).await,
        format!(
            "* {url}/desk  registered on another machine, online\n    web  127.0.0.1:8080\n\
             * {url}/desk  registered on this machine, its state unknown\n    no services\n\
             \n* the default broker's: named without it, as in desk\n"
        ),
    );
    let listed = json(home.path(), &["list", "--json"]).await;
    let each = listed["tunnels"].as_array().unwrap().iter();
    let each: Vec<_> = each.map(|it| (&it["id"], &it["registered_here"])).collect();
    assert_eq!(
        each,
        [
            (&json!("id-of-the-new-desk"), &json!(false)),
            (&json!("id-of-desk"), &json!(true)),
        ],
    );
    // The name is still the record's here, which is how it is deleted.
    let shown = said(home.path(), &["show", "desk"]).await;
    assert_eq!(
        shown,
        format!(
            "{url}/desk  registered on this machine, its state unknown\n  no services\n{ANY}{NONE_ALLOWED}"
        ),
    );
    assert_eq!(
        json(home.path(), &["show", "desk", "--json"]).await["id"],
        "id-of-desk"
    );
}

/// Two owners' tunnels of one name at one broker, or one whose record outlived it, on one
/// device: each is named by its full name, `@` and the shortest start of its id that tells
/// it from the other, of at least 8 characters.
#[tokio::test]
async fn two_tunnels_of_one_full_name_registered_here_are_each_named_by_the_start_of_its_id() {
    let home = tempfile::tempdir().unwrap();
    let broker = "https://broker.example";
    let (mine, yours) = (
        "3f2a91c0-5b7e-4d21-9c3a-0e8f6d4b1a27",
        "3f2a91c0-77aa-4e39-a6d5-71b9c3e0f8a2",
    );
    registered_here(home.path(), mine, "desk", broker);
    registered_here(home.path(), yours, "desk", broker);
    registered_here(home.path(), "id-of-desk", "desk", "https://other.example");
    registered_here(home.path(), "id-of-shed", "shed", broker);
    let (mine_named, yours_named) = (
        "broker.example/desk@3f2a91c0-5",
        "broker.example/desk@3f2a91c0-7",
    );

    // The bare name's error, and the full name's, give each in that form.
    assert_eq!(
        refused(home.path(), &["show", "desk"]).await,
        format!(
            "more than one tunnel named desk is registered on this machine: name it in full, \
             as one of:\n  {mine_named}\n  {yours_named}\n  other.example/desk\n"
        ),
    );
    let either = format!(
        "more than one tunnel named broker.example/desk is registered on this machine: name \
         it with the start of its id, as one of:\n  {mine_named}\n  {yours_named}\n"
    );
    assert_eq!(
        refused(home.path(), &["show", "broker.example/desk"]).await,
        either
    );
    // A start that both have is either's.
    let both = "broker.example/desk@3f2a91c0";
    assert_eq!(refused(home.path(), &["show", both]).await, either);
    assert_eq!(
        refused(home.path(), &["show", "broker.example/desk@0000"]).await,
        format!(
            "no tunnel named broker.example/desk whose id starts with 0000 is registered on \
             this machine\nRegistered on this machine, by its full name:\n  {mine_named}\n  \
             {yours_named}\n  other.example/desk\n"
        ),
    );

    // Either is shown by that name, the whole id too, and listed by it.
    assert_eq!(
        said(home.path(), &["show", yours_named]).await,
        format!(
            "{yours_named}  registered on this machine, its state unknown\n  no services\n\
             {ANY}{NONE_ALLOWED}"
        ),
    );
    let whole = format!("broker.example/desk@{yours}");
    assert_eq!(
        json(home.path(), &["show", &whole, "--json"]).await["id"],
        yours
    );
    assert_eq!(
        said(home.path(), &["list"]).await,
        format!(
            "  {mine_named}  registered on this machine, its state unknown\n    no services\n\
             \x20 {yours_named}  registered on this machine, its state unknown\n    no services\n\
             \x20 broker.example/shed  registered on this machine, its state unknown\n    no \
             services\n\
             \x20 other.example/desk  registered on this machine, its state unknown\n    no \
             services\n"
        ),
    );
    // One that no other here shares a full name with is named as before, and with its id.
    said(home.path(), &["show", "broker.example/shed@id-of-shed"]).await;
}

/// A name ending in `@` gives no start of an id, and every id starts with nothing: it is
/// refused by every command that takes a tunnel, before anything is asked, though one tunnel
/// of that name is registered here and its broker lists it (#178).
#[tokio::test]
async fn a_name_with_nothing_after_its_at_is_refused_unasked_and_asks_for_the_start_of_its_id() {
    let (work, home) = signed_in().await;
    let url = &*work.url;
    let mut desk = listed("desk", "web", 8080);
    desk["id"] = json!("id-of-desk");
    work.state().tunnels.push(desk);
    registered_here(home.path(), "id-of-desk", "desk", url);
    let asked = work.state().asked.len();

    for given in ["desk@", &format!("{url}/desk@"), "elsewhere.example/desk@"] {
        for arguments in [
            &["show", given][..],
            &["connect", given],
            &["disconnect", given],
            &["service", "add", given, "ssh", "22"],
            &["service", "set", given, "web", "8081"],
            &["service", "remove", given, "web"],
            &["service", "allow", given, "22"],
            &["service", "disallow", given, "22"],
            &["delete", given],
        ] {
            assert_eq!(
                refused(home.path(), arguments).await,
                format!(
                    "{given} gives nothing after @: give the start of its id, as in \
                     TUNNEL@ID or BROKER/TUNNEL@ID\n"
                ),
                "{arguments:?}"
            );
        }
    }
    assert_eq!(work.state().asked.len(), asked);
    // It is still registered here, and named as before.
    said(home.path(), &["show", "desk@id-of-de"]).await;
}

#[tokio::test]
async fn of_two_owners_tunnels_of_one_name_here_the_broker_s_is_the_one_of_its_id() {
    let (work, home) = signed_in().await;
    let url = &*work.url;
    let mut desk = listed("desk", "web", 8080);
    desk["id"] = json!("id-of-mine");
    work.state().tunnels.push(desk);
    registered_here(home.path(), "id-of-mine", "desk", url);
    registered_here(home.path(), "id-of-yours", "desk", url);
    let (mine, yours) = (
        format!("{url}/desk@id-of-mi"),
        format!("{url}/desk@id-of-yo"),
    );

    assert_eq!(
        said(home.path(), &["list"]).await,
        format!(
            "* {mine}  registered on this machine, online\n    web  127.0.0.1:8080\n\
             * {yours}  registered on this machine, its state unknown\n    no services\n\
             \n* the default broker's: named without it, as in desk\n"
        ),
    );
    assert_eq!(
        refused(home.path(), &["show", "desk"]).await,
        format!(
            "more than one tunnel named {url}/desk is registered on this machine: name it with \
             the start of its id, as one of:\n  {mine}\n  {yours}\n"
        ),
    );
    let shown = said(home.path(), &["show", "desk@id-of-mi"]).await;
    assert!(
        shown.starts_with(&format!("{mine}  registered on this machine, online\n")),
        "{shown}"
    );
    let shown = said(home.path(), &["show", &yours]).await;
    assert!(
        shown.starts_with(&format!(
            "{yours}  registered on this machine, its state unknown\n"
        )),
        "{shown}"
    );
    // What JSON gives as a full name is one that the program takes back.
    let listed: serde_json::Value =
        serde_json::from_str(&said(home.path(), &["list", "--json"]).await).unwrap();
    let full_names: Vec<&str> = (listed["tunnels"].as_array().unwrap().iter())
        .map(|it| it["full_name"].as_str().unwrap())
        .collect();
    assert_eq!(full_names, [mine.as_str(), yours.as_str()]);
    let shown: serde_json::Value =
        serde_json::from_str(&said(home.path(), &["show", &yours, "--json"]).await).unwrap();
    assert_eq!(shown["full_name"], json!(yours));

    // The other owner's is not the broker's tunnel of that name: connect does not lead to
    // the person's own in its place, and saves nothing.
    let refusal = refused(home.path(), &["connect", &yours, "web:9999", "--save"]).await;
    assert!(refusal.contains("has no tunnel of yours"), "{refusal}");
    assert!(!home.path().join("listeners.json").exists());
    // One named by its id is connected to by that id, and said with it.
    let saved = said(home.path(), &["connect", &mine, "web:9999", "--save"]).await;
    assert!(saved.contains(&mine), "{saved}");
    // A tunnel that is made has no id yet, and `@` is in no name.
    let refusal = refused(home.path(), &["create", &yours]).await;
    assert!(refusal.starts_with("invalid name"), "{refusal}");
}

#[tokio::test]
async fn an_address_that_two_brokers_name_is_neither_s() {
    // On a device nobody is signed in on: two brokers each say that one address is theirs.
    let home = tempfile::tempdir().unwrap();
    let (one, other, both) = (
        "https://one.example",
        "https://other.example",
        "https://both.example",
    );
    for (id, name, broker) in [("id-of-home", "home", one), ("id-of-barn", "barn", other)] {
        registered_here(home.path(), id, name, broker);
        let folder = home.path().join("tunnels").join(id);
        let addresses = json!([broker, both]).to_string();
        std::fs::write(folder.join("addresses.json"), addresses).unwrap();
    }
    registered_here(home.path(), "id-of-home-2", "home", other);
    let folder = home.path().join("tunnels").join("id-of-home-2");
    let addresses = json!([other, both]).to_string();
    std::fs::write(folder.join("addresses.json"), addresses).unwrap();

    // A tunnel of either is not named by it, whether one or both have one of that name.
    let either = "both.example is an address of more than one broker: name the tunnel by \
                  one of theirs\n  one.example\n  other.example\n";
    for name in ["both.example/home", "both.example/barn"] {
        assert_eq!(
            refused(home.path(), &["show", name]).await,
            either,
            "{name}"
        );
        assert_eq!(
            refused(home.path(), &["delete", name]).await,
            either,
            "{name}"
        );
    }
    assert!(home.path().join("tunnels/id-of-home").exists());
    assert!(home.path().join("tunnels/id-of-home-2").exists());
}

#[tokio::test]
async fn a_broker_signed_in_to_through_two_of_its_addresses_lists_each_tunnel_once() {
    // One broker, at two addresses that each serve it.
    let (work, home) = signed_in().await;
    let other = Deployment::start().await;
    let (url, other_url) = (&*work.url, &*other.url);
    work.state().addresses.push(other_url.into());
    other.state().addresses.push(url.into());
    for deployment in [&work, &other] {
        deployment.state().tunnels.push(listed("desk", "web", 8080));
    }
    assert!(sign_in(home.path(), other_url).await.succeeded);
    said(home.path(), &["auth", "whoami"]).await;

    assert_eq!(
        said(home.path(), &["list"]).await,
        format!(
            "* {url}/desk  registered on another machine, online\n    web  127.0.0.1:8080\n\
             \n* the default broker's: named without it, as in desk\n"
        ),
    );
}

#[tokio::test]
async fn show_on_the_tunnel_s_device_adds_each_service_s_plain_access() {
    let (work, home) = signed_in().await;
    let url = &*work.url;
    // As the broker last heard of it.
    work.state().tunnels.push(listed("desk", "web", 8080));
    registered_here(home.path(), "id-of-desk", "desk", url);
    for arguments in [
        &["service", "add", "desk", "web", "8080"][..],
        &["service", "add", "desk", "echo", "9000"],
        &["service", "set", "desk", "echo", "--plain-access", "on"],
    ] {
        said(home.path(), arguments).await;
    }

    let shown = said(home.path(), &["show", "desk"]).await;

    assert_eq!(
        shown,
        format!(
            "{url}/desk  registered on this machine, online\n\
             \x20 echo  127.0.0.1:9000  plain access on\n\
             \x20 web  127.0.0.1:8080  plain access off\n{ANY}{NONE_ALLOWED}"
        ),
    );
    assert_eq!(
        said(home.path(), &["show", &format!("{url}/desk")]).await,
        shown
    );
}

/// What `set --encryption hybrid` says on a tunnel's device where no agent runs.
fn hybrid_said(full: &str) -> String {
    format!(
        "Set {full} on this machine to require the hybrid key exchange: its sessions are \
         encrypted with Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256 alone, and those of the \
         other encryption protocol end. A client older than 0.2.0 can no longer reach it.\n\
         To take either encryption protocol again: zae-tunnel set {full} --encryption any\n\
         No agent runs on this machine. To serve it: zae-tunnel agent run\n"
    )
}

#[tokio::test]
async fn set_encryption_on_the_tunnel_s_device_changes_it_and_says_what_it_did() {
    let (work, home) = signed_in().await;
    let url = &*work.url;
    work.state().tunnels.push(listed("desk", "web", 8080));
    registered_here(home.path(), "id-of-desk", "desk", url);
    let full = format!("{url}/desk");
    let shown = |encryption: &str| {
        format!(
            "{full}  registered on this machine, online\n  no services\n\
             Encryption: {encryption}\n{NONE_ALLOWED}"
        )
    };
    // A tunnel that nobody set.
    assert_eq!(said(home.path(), &["show", "desk"]).await, shown("any"));

    let hybrid = said(home.path(), &["set", "desk", "--encryption", "hybrid"]).await;

    assert_eq!(hybrid, hybrid_said(&full));
    assert_eq!(said(home.path(), &["show", "desk"]).await, shown("hybrid"));
    let shown_json = json(home.path(), &["show", "desk", "--json"]).await;
    assert_eq!(shown_json["encryption"], "hybrid");
    assert_eq!(
        said(home.path(), &["set", &full, "--encryption", "hybrid"]).await,
        format!("{full} requires the hybrid key exchange already.\n")
    );
    let any = said(home.path(), &["set", "desk", "--encryption", "any"]).await;
    assert_eq!(
        any,
        format!(
            "Set {full} on this machine to take a session of either encryption protocol: a \
             client older than 0.2.0 can reach it again.\n\
             No agent runs on this machine. To serve it: zae-tunnel agent run\n"
        )
    );
    assert_eq!(
        said(home.path(), &["set", "desk", "--encryption", "any"]).await,
        format!("{full} takes either encryption protocol already.\n")
    );
    assert_eq!(said(home.path(), &["show", "desk"]).await, shown("any"));
    // The broker was asked nothing of it: it is told nothing of it but by the agent.
    assert!(work.state().service_requests.is_empty());
}

/// A plain session has no tunnel layer, so no encryption, whatever the tunnel requires:
/// `set --encryption hybrid` says so where a service of the tunnel has plain access, and
/// gives the command that turns it off (#325).
#[tokio::test]
async fn set_encryption_hybrid_says_that_a_plain_session_has_no_encryption_where_a_service_has_plain_access()
 {
    let (work, home) = signed_in().await;
    let url = &*work.url;
    work.state().tunnels.push(listed("desk", "web", 8080));
    registered_here(home.path(), "id-of-desk", "desk", url);
    let full = format!("{url}/desk");
    for arguments in [
        &["service", "add", "desk", "web", "8080"][..],
        &["service", "add", "desk", "echo", "9000"],
        &["service", "set", "desk", "echo", "--plain-access", "on"],
    ] {
        said(home.path(), arguments).await;
    }
    let plain = |names: &str, each: &[&str]| {
        let off: String = each
            .iter()
            .map(|name| {
                format!(
                    "To turn it off for {name}: zae-tunnel service set {full} {name} \
                     --plain-access off\n"
                )
            })
            .collect();
        format!(
            "A plain session has no encryption, whatever the tunnel requires, and plain access \
             is on for {names}: AWS can read and alter what a plain session carries there.\n\
             {off}"
        )
    };

    let hybrid = said(home.path(), &["set", "desk", "--encryption", "hybrid"]).await;

    let (set, agent) = hybrid_said(&full)
        .split_once("No agent runs")
        .map(|(set, rest)| (set.to_owned(), format!("No agent runs{rest}")))
        .unwrap();
    assert_eq!(hybrid, format!("{set}{}{agent}", plain("echo", &["echo"])));
    said(
        home.path(),
        &["service", "set", "desk", "web", "--plain-access", "on"],
    )
    .await;
    assert_eq!(
        said(home.path(), &["set", "desk", "--encryption", "hybrid"]).await,
        format!(
            "{full} requires the hybrid key exchange already.\n{}",
            plain("echo, web", &["echo", "web"])
        )
    );
    assert_eq!(
        said(home.path(), &["set", "desk", "--encryption", "any"]).await,
        format!(
            "Set {full} on this machine to take a session of either encryption protocol: a \
             client older than 0.2.0 can reach it again.\n\
             No agent runs on this machine. To serve it: zae-tunnel agent run\n"
        )
    );

    // While an agent older than 0.2.0 runs, what it does not take up is said last.
    let lock = Lock::take(&home.path().join("agent.lock")).unwrap();
    assert!(lock.is_some());
    let status = json!({
        "rate_cap": null,
        "tunnels": [{"id": "id-of-desk", "broker": url, "name": "desk", "services": []}],
        "listeners": [],
    });
    std::fs::write(home.path().join("agent-status.json"), status.to_string()).unwrap();
    let hybrid = said(home.path(), &["set", "desk", "--encryption", "hybrid"]).await;
    let already = said(home.path(), &["set", "desk", "--encryption", "hybrid"]).await;
    let both = plain("echo, web", &["echo", "web"]);
    assert_eq!(hybrid, format!("{set}{both}{OLDER_AGENT}"));
    assert_eq!(
        already,
        format!("{full} requires the hybrid key exchange already.\n{both}{OLDER_AGENT}")
    );
    drop(lock);
}

/// What `set --encryption` says, after what it set, while an agent older than 0.2.0 runs.
const OLDER_AGENT: &str = "The agent that runs on this machine is older than 0.2.0, and does not \
     take it up: until an agent of this release runs in its place, the tunnel's sessions have \
     the first encryption protocol, Noise_IK_25519_ChaChaPoly_SHA256, alone.\n\
     To run this release's agent: stop that one, then zae-tunnel agent run, or where it is \
     installed, zae-tunnel agent uninstall and zae-tunnel agent install\n";

/// An agent older than 0.2.0 knows no setting of the encryption, and runs on as it did: the
/// command does not say that it takes the change up (#324).
#[tokio::test]
async fn set_encryption_while_an_agent_older_than_0_2_0_runs_says_that_it_does_not_take_it_up() {
    let (work, home) = signed_in().await;
    let url = &*work.url;
    registered_here(home.path(), "id-of-desk", "desk", url);
    let full = format!("{url}/desk");
    // As such an agent runs: it holds the lock, and what it writes of what it serves names
    // the tunnel with no encryption (`Kept` in `crates/zae-tunnel/src/agent/status.rs` at
    // `v0.1.1`).
    let lock = Lock::take(&home.path().join("agent.lock")).unwrap();
    assert!(lock.is_some());
    // Of an agent that has said nothing yet of what it serves, nothing is known but that it
    // runs.
    let within = "\nThe agent that runs on this machine takes it up within seconds.\n";
    let hybrid = said(home.path(), &["set", "desk", "--encryption", "hybrid"]).await;
    assert!(hybrid.ends_with(within), "{hybrid}");
    said(home.path(), &["set", "desk", "--encryption", "any"]).await;
    let status = json!({
        "rate_cap": null,
        "tunnels": [{"id": "id-of-desk", "broker": url, "name": "desk", "services": []}],
        "listeners": [],
    });
    let file = home.path().join("agent-status.json");
    std::fs::write(&file, status.to_string()).unwrap();

    let hybrid = said(home.path(), &["set", "desk", "--encryption", "hybrid"]).await;
    let already = said(home.path(), &["set", "desk", "--encryption", "hybrid"]).await;
    let any = said(home.path(), &["set", "desk", "--encryption", "any"]).await;

    let set = hybrid_said(&full);
    let set =
        set.strip_suffix("No agent runs on this machine. To serve it: zae-tunnel agent run\n");
    assert_eq!(hybrid, format!("{}{OLDER_AGENT}", set.unwrap()));
    assert_eq!(
        already,
        format!("{full} requires the hybrid key exchange already.\n{OLDER_AGENT}")
    );
    assert!(any.ends_with(&format!("again.\n{OLDER_AGENT}")), "{any}");

    // What such an agent serves names a tunnel registered since its last look nowhere: it
    // is the agent's release that says.
    let mut other = status.clone();
    other["tunnels"][0]["id"] = json!("id-of-shed");
    std::fs::write(&file, other.to_string()).unwrap();
    let hybrid = said(home.path(), &["set", "desk", "--encryption", "hybrid"]).await;
    assert!(hybrid.ends_with(OLDER_AGENT), "{hybrid}");
    said(home.path(), &["set", "desk", "--encryption", "any"]).await;

    // An agent of this release says what it requires of each tunnel's encryption.
    let mut status = status;
    status["tunnels"][0]["encryption"] = json!("any");
    std::fs::write(&file, status.to_string()).unwrap();
    let hybrid = said(home.path(), &["set", "desk", "--encryption", "hybrid"]).await;
    assert!(hybrid.ends_with(within), "{hybrid}");
    drop(lock);
}

#[tokio::test]
async fn set_encryption_where_the_tunnel_is_not_registered_changes_nothing_and_names_the_device() {
    let (work, home) = signed_in().await;
    let url = &*work.url;
    work.state().tunnels.push(listed("desk", "web", 8080));

    for word in ["hybrid", "any"] {
        assert_eq!(
            refused(home.path(), &["set", "desk", "--encryption", word]).await,
            format!(
                "{url}/desk is not registered on this machine: the encryption that a tunnel \
                 requires is set at the device it is registered on alone, and nothing was asked \
                 of its broker\n\
                 At the device: zae-tunnel set {url}/desk --encryption {word}\n"
            ),
        );
    }
    assert!(work.state().service_requests.is_empty());
    let shown = said(home.path(), &["show", "desk"]).await;
    assert!(shown.ends_with(&format!("{AT_THE_DEVICE}\n")), "{shown}");
    let shown = json(home.path(), &["show", "desk", "--json"]).await;
    assert_eq!(shown["encryption"], json!(null));
}

#[tokio::test]
async fn set_encryption_on_a_list_broken_by_hand_writes_nothing_over_it() {
    let (work, home) = signed_in().await;
    let url = &*work.url;
    registered_here(home.path(), "id-of-desk", "desk", url);
    // Joined a part at a time, so that on Windows it is printed as the program prints it.
    let file = home
        .path()
        .join("tunnels")
        .join("id-of-desk")
        .join("encryption.json");
    let broken = r#"{"encryption":"post-quantum"}"#;
    std::fs::write(&file, broken).unwrap();

    // Removed, the file takes the tunnel back to `any`, and leaves its services as they are.
    let mend = format!(
        "\nMend the file. Removed, it leaves the tunnel taking either encryption protocol \
         until it is set again: zae-tunnel set {url}/desk --encryption hybrid\n"
    );
    for arguments in [
        &["set", "desk", "--encryption", "any"][..],
        &["service", "add", "desk", "ssh", "22"],
    ] {
        let why = refused(home.path(), arguments).await;

        assert!(
            why.starts_with(&format!("nothing is changed: {}", file.display())),
            "{why}"
        );
        assert!(why.contains("unknown variant `post-quantum`"), "{why}");
        assert!(why.ends_with(&mend), "{why}");
    }
    assert_eq!(std::fs::read_to_string(&file).unwrap(), broken);
}

/// What a run prints as JSON, which is all that it prints on its standard output.
async fn json(home: &Path, arguments: &[&str]) -> serde_json::Value {
    let run = run(home, arguments).await;
    assert!(run.succeeded && run.stderr.is_empty(), "{run:?}");
    serde_json::from_str(&run.stdout).unwrap_or_else(|error| panic!("{error}: {run:?}"))
}

#[tokio::test]
async fn list_show_and_whoami_print_one_json_document_and_no_other_command_does() {
    let (work, home) = signed_in().await;
    let url = &*work.url;
    work.state().tunnels.push(listed("desk", "web", 8080));
    said(home.path(), &["create", "home"]).await;
    registered_here(home.path(), "id-of-desk", "desk", url);
    registered_here(home.path(), "id-of-shed", "shed", "https://broker.example");
    for arguments in [
        &["service", "add", "desk", "web", "8080"][..],
        &["service", "set", "desk", "web", "--plain-access", "on"],
        &["service", "add", "broker.example/shed", "ssh", "22"],
    ] {
        said(home.path(), arguments).await;
    }
    // Each service says the address of its saved listener here, of which it has none.
    let web = json!({"name": "web", "host": "127.0.0.1", "port": 8080, "saved_listener": null});

    let mut listed = json(home.path(), &["list", "--json"]).await;

    let waiting = listed["tunnels"][1]
        .as_object_mut()
        .unwrap()
        .remove("code_expires_in");
    assert_eq!(waiting, Some(json!(600)));
    assert_eq!(
        listed,
        json!({"tunnels": [
            {
                "id": "id-of-desk",
                "full_name": format!("{url}/desk"),
                "broker": url,
                "name": "desk",
                "default": true,
                "state": "registered",
                "online": true,
                "registered_here": true,
                "services": [web],
            },
            {
                "id": "id-of-home",
                "full_name": format!("{url}/home"),
                "broker": url,
                "name": "home",
                "default": true,
                "state": "not registered yet",
                "online": false,
                "registered_here": false,
                "services": [],
            },
            {
                "id": "id-of-shed",
                "full_name": "broker.example/shed",
                "broker": "https://broker.example",
                "name": "shed",
                "default": false,
                "state": "unknown",
                "online": null,
                "registered_here": true,
                "services": [
                    {"name": "ssh", "host": "127.0.0.1", "port": 22, "saved_listener": null},
                ],
            },
        ]}),
    );
    assert_eq!(
        json(home.path(), &["show", "desk", "--json"]).await,
        json!({
            "id": "id-of-desk",
            "full_name": format!("{url}/desk"),
            "broker": url,
            "name": "desk",
            "default": true,
            "state": "registered",
            "online": true,
            "registered_here": true,
            "services": [
                {
                    "name": "web",
                    "host": "127.0.0.1",
                    "port": 8080,
                    "saved_listener": null,
                    "plain_access": true,
                },
            ],
            "allowed": [],
            "encryption": "any",
            "changes": [],
        }),
    );
    // Where its broker is not asked, what was asked from elsewhere is not known.
    let shed = json(home.path(), &["show", "broker.example/shed", "--json"]).await;
    assert_eq!(shed["changes"], json!(null));
    // Elsewhere, plain access, what may be added from elsewhere and the encryption it
    // requires are not known.
    let home_shown = json(home.path(), &["show", "--json", "home"]).await;
    assert_eq!(home_shown["registered_here"], false);
    assert_eq!(home_shown["services"], json!([]));
    assert_eq!(home_shown["allowed"], json!(null));
    assert_eq!(home_shown["encryption"], json!(null));
    assert_eq!(
        json(home.path(), &["auth", "whoami", "--json"]).await,
        json!({
            "default": url,
            "brokers": [{"broker": url, "default": true, "person": "a-person", "error": null}],
        }),
    );

    for arguments in [
        &["create", "barn", "--json"][..],
        &["connect", "desk", "web", "--json"],
        &["disconnect", "desk", "--json"],
        &["delete", "desk", "--json"],
        &["auth", "switch", url, "--json"],
        &["service", "remove", "desk", "web", "--json"],
    ] {
        let stderr = refused(home.path(), arguments).await;
        assert!(
            stderr.starts_with("error: unexpected argument '--json' found"),
            "{arguments:?}: {stderr}"
        );
    }
}

#[tokio::test]
async fn a_broker_that_does_not_answer_fails_list_and_the_rest_is_listed() {
    let (work, home) = signed_in().await;
    let own = Deployment::start().await;
    assert!(sign_in(home.path(), &own.url).await.succeeded);
    own.state().tunnels.push(listed("nas", "files", 445));
    registered_here(home.path(), "id-of-desk", "desk", &work.url);
    let (work_url, own_url) = (work.url.clone(), &*own.url);
    work.stop();

    let listed = run(home.path(), &["list"]).await;

    assert!(!listed.succeeded, "{listed:?}");
    assert_eq!(
        listed.stdout,
        format!(
            "  {own_url}/nas  registered on another machine, online\n    files  127.0.0.1:445\n\
             * {work_url}/desk  registered on this machine, its state unknown\n    no services\n\
             \n* the default broker's: named without it, as in desk\n"
        ),
    );
    assert!(
        listed.stderr.starts_with("broker unreachable: "),
        "{listed:?}"
    );
    // show is list for one tunnel: the device's record, and the broker's error.
    let shown = run(home.path(), &["show", "desk"]).await;
    assert!(!shown.succeeded, "{shown:?}");
    assert_eq!(
        shown.stdout,
        format!(
            "{work_url}/desk  registered on this machine, its state unknown\n  no services\n\
             {ANY}{NONE_ALLOWED}"
        ),
    );
    assert!(
        shown.stderr.starts_with("broker unreachable: "),
        "{shown:?}"
    );
    let shown = run(home.path(), &["show", "desk", "--json"]).await;
    assert!(!shown.succeeded, "{shown:?}");
    let document: serde_json::Value = serde_json::from_str(&shown.stdout).unwrap();
    assert_eq!(document["state"], "unknown");
    assert!(
        shown.stderr.starts_with("broker unreachable: "),
        "{shown:?}"
    );
    let whoami = run(home.path(), &["auth", "whoami", "--json"]).await;
    assert!(!whoami.succeeded, "{whoami:?}");
    let document: serde_json::Value = serde_json::from_str(&whoami.stdout).unwrap();
    assert_eq!(document["brokers"][0]["person"], json!(null));
    let error = document["brokers"][0]["error"].as_str().unwrap();
    assert!(error.starts_with("broker unreachable: "), "{error}");
    assert_eq!(document["brokers"][1]["person"], "a-person");
    let said = format!("{work_url} (default): broker unreachable: ");
    assert!(whoami.stderr.starts_with(&said), "{whoami:?}");
}

#[tokio::test]
async fn show_prints_one_json_document_where_the_device_s_services_cannot_be_read() {
    let (work, home) = signed_in().await;
    let url = &*work.url;
    work.state().tunnels.push(listed("desk", "web", 8080));
    registered_here(home.path(), "id-of-desk", "desk", url);
    let services = home.path().join("tunnels/id-of-desk/services.json");
    std::fs::write(services, "not a list of services").unwrap();

    let text = said(home.path(), &["show", "desk"]).await;
    let shown = json(home.path(), &["show", "desk", "--json"]).await;

    assert!(text.contains("not readable: "), "{text}");
    assert_eq!(shown["services"], json!(null));
    let why = shown["services_unreadable"].as_str().unwrap_or_default();
    assert!(!why.is_empty(), "{shown}");
}

#[tokio::test]
async fn a_tunnel_registered_here_that_its_broker_does_not_list_is_shown_from_the_device() {
    let (work, home) = signed_in().await;
    let url = &*work.url;
    // Another owner's, as a device may hold.
    registered_here(home.path(), "id-of-barn", "barn", url);

    assert_eq!(
        said(home.path(), &["show", "barn"]).await,
        format!(
            "{url}/barn  registered on this machine, its state unknown\n  no services\n\
             {ANY}{NONE_ALLOWED}"
        ),
    );
}

#[tokio::test]
async fn an_owner_deletes_a_tunnel_through_its_broker_from_any_machine() {
    let (deployment, home) = signed_in().await;
    let url = &*deployment.url;
    for name in ["home", "desk"] {
        said(home.path(), &["create", name]).await;
    }
    // Another broker's, of the same name, registered here.
    registered_here(home.path(), "id-of-home", "home", "https://broker.example");

    let removed = run(home.path(), &["delete", "home"]).await;

    assert!(removed.succeeded, "{removed:?}");
    assert_eq!(
        removed.stdout,
        format!(
            "Deleted {url}/home through its broker, which ended its sessions and freed its \
             name.\n"
        ),
    );
    assert_eq!(removed.stderr, "");
    let listed = said(home.path(), &["list", url]).await;
    assert!(listed.starts_with(&format!("* {url}/desk  ")), "{listed}");
    assert!(!listed.contains("/home"), "{listed}");
    // Nothing of this machine's is touched.
    assert!(home.path().join("tunnels/id-of-home").exists());
    assert_eq!(
        refused(home.path(), &["delete", "home"]).await,
        format!(
            "the default broker, {url}, has no tunnel of yours named home\n\
             Registered on this machine, by its full name:\n  broker.example/home\n"
        ),
    );
    assert!(
        said(home.path(), &["delete", &format!("{url}/desk")])
            .await
            .starts_with(&format!("Deleted {url}/desk through its broker"))
    );
}

#[tokio::test]
async fn delete_of_a_broker_nobody_is_signed_in_to_says_how_to_sign_in() {
    let deployment = Deployment::start().await;
    let home = tempfile::tempdir().unwrap();
    let url = &*deployment.url;

    let refused = refused(home.path(), &["delete", &format!("{url}/home")]).await;

    assert!(refused.starts_with("sign-in needed: "), "{refused}");
    assert!(
        refused.ends_with(&format!("\nTo sign in: zae-tunnel auth login {url}\n")),
        "{refused}"
    );
    assert_eq!(deployment.state().asked, Vec::<String>::new());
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
    let ask = async |name| run(home.path(), &["create", name]).await;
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
    deployment
        .state()
        .answers
        .insert("/tunnels", refused.clone());
    deployment.state().answers.insert("/remove", refused);
    for arguments in [&["list", url][..], &["create", "desk"], &["delete", "desk"]] {
        let run = run(home.path(), arguments).await;
        assert!(!run.succeeded);
        assert!(run.stderr.starts_with("sign-in needed: "), "{run:?}");
        let next = format!("zae-tunnel auth login {url}");
        assert!(run.stderr.contains(&next), "{run:?}");
    }
}

/// `connect` as it runs, and where it says that it listens.
struct Connected {
    /// Where each listener is, with its service, as it printed them.
    listening: Vec<(SocketAddr, String)>,
    /// Where the first listener is.
    address: SocketAddr,
    /// What it prints for a person.
    said: Lines<BufReader<ChildStderr>>,
    /// What it prints besides.
    rest: Lines<BufReader<ChildStdout>>,
    program: Child,
}

impl Connected {
    /// The program, once it printed where its first listener is.
    async fn start(program: Command) -> Connected {
        Connected::listening(program, 1).await
    }

    /// The program, once it printed where each of so many listeners is.
    async fn listening(mut program: Command, listeners: usize) -> Connected {
        let mut program = program.spawn().unwrap();
        let mut lines = BufReader::new(program.stdout.take().unwrap()).lines();
        let mut said = BufReader::new(program.stderr.take().unwrap()).lines();
        let mut listening = Vec::new();
        while listening.len() < listeners {
            let line = timeout(Duration::from_secs(20), lines.next_line()).await;
            let line = line.expect("it prints no address").unwrap();
            let Some(line) = line else {
                panic!("no address: {:?}", said.next_line().await);
            };
            let (address, service) = line.split_once("  ").expect("an address and a service");
            listening.push((address.parse().unwrap(), service.to_owned()));
        }
        Connected {
            address: listening[0].0,
            listening,
            said,
            rest: lines,
            program,
        }
    }

    /// Where the listener of a service is.
    fn of(&self, service: &str) -> SocketAddr {
        let mut each = self.listening.iter();
        let found = each.find(|(_, it)| it == service);
        found
            .unwrap_or_else(|| panic!("no listener of {service}"))
            .0
    }

    /// The next line that it prints for a person.
    async fn says(&mut self) -> String {
        let line = timeout(Duration::from_secs(20), self.said.next_line()).await;
        let line = line.expect("it says nothing more").unwrap();
        line.expect("it is gone")
    }

    /// What an HTTP client that knows nothing of any tunnel gets.
    async fn fetch(&self, path: &str) -> std::io::Result<String> {
        fetch(self.address, path).await
    }
}

/// What an HTTP client that knows nothing of any tunnel gets at an address.
async fn fetch(address: SocketAddr, path: &str) -> std::io::Result<String> {
    let mut connection = TcpStream::connect(address).await?;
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

/// What the echo service sends back of a line, through a listener.
async fn echoed(address: SocketAddr, line: &str) -> String {
    let mut connection = TcpStream::connect(address).await.unwrap();
    connection.write_all(line.as_bytes()).await.unwrap();
    let mut back = vec![0; line.len()];
    let read = timeout(Duration::from_secs(20), connection.read_exact(&mut back));
    read.await.expect("no echo").unwrap();
    String::from_utf8(back).unwrap()
}

/// The broker's listing of the tunnel `home`, with these services.
fn home_with(deployment: &Deployment, services: &[&str]) {
    let services: Vec<_> = (services.iter().enumerate())
        .map(|(at, name)| json!({"name": name, "host": "127.0.0.1", "port": 9000 + at}))
        .collect();
    let tunnel = json!({"name": "home", "online": true, "services": services});
    deployment.state().tunnels.push(tunnel);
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
async fn connect_opens_each_service_named_in_one_session_and_prints_where() {
    let (deployment, home, ends) = signed_in_with_an_agent().await;
    ends.add_app_service("http").await;
    ends.add_app_service("echo").await;
    home_with(&deployment, &["echo", "http", "sink"]);
    let url = &*deployment.url;

    let arguments = ["connect", "home", "http", "echo"];
    let mut connected = Connected::listening(program(home.path(), &arguments), 2).await;

    let services: Vec<_> = connected.listening.iter().map(|(_, it)| it).collect();
    assert_eq!(services, ["http", "echo"]);
    let ports: Vec<_> = connected.listening.iter().map(|(it, _)| *it).collect();
    assert!(
        ports
            .iter()
            .all(|it| it.ip().is_loopback() && it.port() != 0)
    );
    assert_ne!(ports[0], ports[1]);
    let said = connected.says().await;
    assert_eq!(
        said,
        format!(
            "These ports lead to the services of {url}/home. Any program on this machine can \
             use them. To stop: Ctrl+C"
        )
    );
    assert_eq!(ends.state().asked.len(), 0);

    let answer = fetch(connected.of("http"), "/source/24").await.unwrap();
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
    assert_eq!(echoed(connected.of("echo"), "both\n").await, "both\n");
    // One session, which both use.
    assert_eq!(ends.state().asked.len(), 1);
    assert!(connected.program.try_wait().unwrap().is_none());
}

#[tokio::test]
async fn connect_with_no_service_opens_every_service_the_broker_lists_for_the_tunnel() {
    let (deployment, home, ends) = signed_in_with_an_agent().await;
    ends.add_app_service("http").await;
    ends.add_app_service("echo").await;
    home_with(&deployment, &["http", "echo"]);
    let full = format!("{}/home", deployment.url);

    let arguments = ["connect", &*full];
    let mut connected = Connected::listening(program(home.path(), &arguments), 2).await;

    // In the order that the broker's listing has them, by name.
    let services: Vec<_> = connected.listening.iter().map(|(_, it)| it).collect();
    assert_eq!(services, ["echo", "http"]);
    let said = connected.says().await;
    assert!(said.starts_with(&format!("These ports lead to the services of {full}.")));
    let answer = fetch(connected.of("http"), "/source/24").await.unwrap();
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
    assert_eq!(echoed(connected.of("echo"), "every\n").await, "every\n");
    assert_eq!(ends.state().asked.len(), 1);
    let checked = |service| json!({"tunnel": "home", "service": service});
    assert_eq!(ends.state().checked, [checked("echo"), checked("http")]);

    // A tunnel with none says how to add one.
    deployment.state().tunnels.clear();
    home_with(&deployment, &[]);
    let none = run(home.path(), &arguments).await;
    assert!(!none.succeeded, "{none:?}");
    assert_eq!(none.stdout, "");
    assert_eq!(
        none.stderr,
        format!(
            "{full} has no services\nTo add one, at its device: zae-tunnel service add {full} \
             NAME TARGET\n"
        )
    );
}

#[tokio::test]
async fn connect_prints_a_port_that_leads_to_an_app_on_a_device() {
    let (deployment, home, ends) = signed_in_with_an_agent().await;
    ends.add_app_service("http").await;
    home_with(&deployment, &["http"]);
    let arguments = ["connect", "home", "http"];

    let mut connected = Connected::start(program(home.path(), &arguments)).await;

    assert!(connected.address.ip().is_loopback());
    let said = connected.says().await;
    let leads = format!(
        "This port leads to the service http of {}/home.",
        deployment.url
    );
    assert!(said.starts_with(&leads), "{said}");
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

    let started = format!(
        "A session to {}/home started, encrypted with \
         Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256 (hybrid)",
        deployment.url
    );
    assert_eq!(connected.says().await, started);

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
async fn connect_says_the_encryption_protocol_of_a_session_as_it_starts() {
    let (first, second) = (Protocol::NoiseIk, Protocol::NoiseIkHfs);
    for (reported, encryption) in [
        ([&first, &second], "Noise_IK_25519_ChaChaPoly_SHA256"),
        (
            [&second, &first],
            "Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256 (hybrid)",
        ),
    ] {
        let (deployment, home, ends) = signed_in_with_an_agent().await;
        ends.add_app_service("echo").await;
        home_with(&deployment, &["echo"]);
        ends.state().reported = reported.map(Clone::clone).to_vec();
        let arguments = ["connect", "home", "echo"];
        let mut connected = Connected::start(program(home.path(), &arguments)).await;
        connected.says().await;

        assert_eq!(echoed(connected.address, "first\n").await, "first\n");
        assert_eq!(echoed(connected.address, "again\n").await, "again\n");

        let started = format!(
            "A session to {}/home started, encrypted with {encryption}",
            deployment.url
        );
        assert_eq!(connected.says().await, started);
        // Once: what it says next is of the session that is there.
        ends.unmaps("echo");
        connected.fetch("/").await.unwrap_err();
        assert_eq!(connected.says().await, "refused: service unknown");
    }
}

#[tokio::test]
async fn connect_says_which_end_to_update_for_a_tunnel_that_shares_no_encryption_protocol_with_it()
{
    let (deployment, home, ends) = signed_in_with_an_agent().await;
    ends.add_app_service("echo").await;
    home_with(&deployment, &["echo"]);
    // One of a later release's, which this program does not have.
    let later = "Noise_XXhfs_25519+MLKEM1024_ChaChaPoly_SHA256";
    ends.state().reported = vec![Protocol::Unknown(later.into())];
    let arguments = ["connect", "home", "echo"];
    let mut connected = Connected::start(program(home.path(), &arguments)).await;
    connected.says().await;

    connected.fetch("/").await.unwrap_err();

    assert_eq!(
        connected.says().await,
        "refused: protocol unsupported: the tunnel requires an encryption protocol that this \
         client does not have: update this client"
    );
    assert!(connected.program.try_wait().unwrap().is_none());
}

#[tokio::test]
async fn connect_prints_a_cap_and_aws_s_limit_on_starts_by_name() {
    let (deployment, home, ends) = signed_in_with_an_agent().await;
    ends.add_app_service("http").await;
    home_with(&deployment, &["http"]);
    let arguments = ["connect", "home", "http"];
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
async fn connect_fails_before_anything_listens_for_a_service_the_tunnel_has_not() {
    let (deployment, home, ends) = signed_in_with_an_agent().await;
    home_with(&deployment, &["http", "echo"]);
    let url = &*deployment.url;

    let misspelt = run(home.path(), &["connect", "home", "http", "ehco", "db:5432"]).await;

    assert!(!misspelt.succeeded, "{misspelt:?}");
    assert_eq!(misspelt.stdout, "");
    assert_eq!(
        misspelt.stderr,
        format!("{url}/home has no service named ehco or db: its services are echo, http\n")
    );
    // Nothing was checked, so nothing listened.
    assert!(ends.state().checked.is_empty());
    assert_eq!(ends.state().asked.len(), 0);

    // A tunnel that the broker does not list.
    let missing = run(home.path(), &["connect", "hoem"]).await;
    assert!(!missing.succeeded, "{missing:?}");
    assert_eq!(
        missing.stderr,
        format!("the default broker, {url}, has no tunnel of yours named hoem\n")
    );

    // What the broker refuses at its check, though it lists it.
    let none = json!({"error": "no_such_service", "message": "you have none"});
    ends.state().refusals.insert("/check", (404, none));
    let refused = run(home.path(), &["connect", "home", "http"]).await;
    assert!(!refused.succeeded, "{refused:?}");
    assert_eq!(refused.stdout, "");
    assert_eq!(refused.stderr, "no such service: you have none\n");
    let checked = json!({"tunnel": "home", "service": "http"});
    assert_eq!(ends.state().checked, [checked]);
    assert_eq!(ends.state().asked.len(), 0);
    assert!(!deployment.state().asked.iter().any(|it| it == "/sessions"));

    let signed_out = sign_out(home.path(), url).await;
    assert!(signed_out.succeeded, "{signed_out:?}");
    let run = run(home.path(), &["connect", &format!("{url}/home")]).await;
    assert!(!run.succeeded, "{run:?}");
    assert!(run.stderr.starts_with("sign-in needed: "), "{run:?}");
    let next = format!("zae-tunnel auth login {url}");
    assert!(run.stderr.contains(&next), "{run:?}");
}

#[tokio::test]
async fn connect_listens_where_it_is_told() {
    let (deployment, home, _ends) = signed_in_with_an_agent().await;
    home_with(&deployment, &["http", "echo"]);
    let first = Connected::start(program(home.path(), &["connect", "home", "http"])).await;
    let port = first.address.port();
    let at = format!("http:{port}");

    let taken = run(home.path(), &["connect", "home", "echo", &at]).await;
    assert!(!taken.succeeded, "{taken:?}");
    assert_eq!(taken.stdout, "");
    let named = format!("port unavailable: 127.0.0.1:{port}: ");
    assert!(taken.stderr.starts_with(&named), "{taken:?}");

    let Connected { mut program, .. } = first;
    program.kill().await.unwrap();
    let everywhere = ["connect", "home", &at, "echo", "--address", "0.0.0.0"];
    let everywhere = self::program(home.path(), &everywhere);
    let mut everywhere = Connected::listening(everywhere, 2).await;
    assert_eq!(everywhere.of("http").to_string(), format!("0.0.0.0:{port}"));
    let echo = everywhere.of("echo");
    assert!(echo.ip().is_unspecified() && echo.port() != port, "{echo}");
    let said = everywhere.says().await;
    assert!(
        said.contains("whoever reaches it over the network"),
        "{said}"
    );

    // What is no port.
    for none in ["http:0", "http:65536", "http:", "http:web"] {
        let refused = run(home.path(), &["connect", "home", none]).await;
        assert!(!refused.succeeded, "{refused:?}");
        assert!(refused.stderr.contains("SERVICE:PORT"), "{refused:?}");
    }
}

/// Sends so many bytes to the test app's sink through a listener, and reads what the sink
/// reports of them.
async fn sunk(address: SocketAddr, bytes: usize) -> String {
    let mut connection = TcpStream::connect(address).await.unwrap();
    connection
        .write_all(format!("{bytes}\n").as_bytes())
        .await
        .unwrap();
    connection.write_all(&vec![7; bytes]).await.unwrap();
    let mut report = String::new();
    let read = connection.read_to_string(&mut report);
    timeout(Duration::from_secs(20), read)
        .await
        .unwrap()
        .unwrap();
    report
}

#[tokio::test]
async fn connect_sends_at_the_cap_it_is_told_over_all_its_ports() {
    let (deployment, home, ends) = signed_in_with_an_agent().await;
    ends.add_app_service("sink").await;
    ends.add_service("drain", &ends.app.sink.to_string());
    home_with(&deployment, &["drain", "sink"]);
    let connect = ["connect", "home"];
    for none in ["0", "-1", "1MB", ""] {
        let cap = format!("--rate-cap={none}");
        let refused = run(home.path(), &[&connect[..], &[&cap]].concat()).await;
        assert!(!refused.succeeded, "{refused:?}");
        assert!(refused.stderr.contains("--rate-cap"), "{refused:?}");
    }

    let capped = [&connect[..], &["--rate-cap", "200000"]].concat();
    let connected = Connected::listening(program(home.path(), &capped), 2).await;
    let began = Instant::now();
    let (sink, drain) = tokio::join!(
        sunk(connected.of("sink"), 150_000),
        sunk(connected.of("drain"), 150_000),
    );

    for report in [sink, drain] {
        assert!(report.starts_with("150000 "), "{report}");
    }
    // The cap is the session's, which both ports share.
    let took = began.elapsed();
    assert!(took > ends::least_at_the_cap(300_000, 200_000), "{took:?}");
    assert_eq!(ends.state().asked.len(), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn connect_runs_until_it_is_stopped_and_then_closes_every_port() {
    let (deployment, home, ends) = signed_in_with_an_agent().await;
    ends.add_app_service("http").await;
    ends.add_app_service("echo").await;
    home_with(&deployment, &["echo", "http"]);
    let connect = ["connect", "home"];
    let mut connected = Connected::listening(program(home.path(), &connect), 2).await;
    let answer = fetch(connected.of("http"), "/source/24").await.unwrap();
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
    assert_eq!(echoed(connected.of("echo"), "stop\n").await, "stop\n");

    let pid = connected.program.id().unwrap().try_into().unwrap();
    let pid = rustix::process::Pid::from_raw(pid).unwrap();
    rustix::process::kill_process(pid, rustix::process::Signal::INT).unwrap();

    let ended = timeout(Duration::from_secs(20), connected.program.wait()).await;
    let ended = ended.expect("it does not stop").unwrap();
    assert!(ended.success(), "{ended}");
    let rest = connected.rest.next_line().await.unwrap();
    assert_eq!(rest.as_deref(), Some("Stopped."));
    for (address, _) in &connected.listening {
        TcpStream::connect(address).await.unwrap_err();
    }
    // Its one session is over.
    let terminated = json!({"session": "session-1"});
    assert_eq!(ends.state().terminated, [terminated]);
    assert!(ends.state().service_at().is_empty());
}

/// What `agent status` says, in a home where nothing is installed.
async fn agent_status(home: &Path) -> String {
    let mut status = program(home, &["agent", "status"]);
    // Where Linux and macOS look for what is installed.
    status.env("HOME", home);
    let output = timeout(Duration::from_secs(20), status.output()).await;
    let output = output.expect("the program does not end").unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[tokio::test]
async fn connect_save_saves_listeners_with_their_address_and_cap_and_returns() {
    let (deployment, home) = signed_in().await;
    home_with(&deployment, &["echo", "http"]);
    let url = &*deployment.url;
    let (http, echo) = (free_port(), free_port());
    let (at_http, at_echo) = (format!("http:{http}"), format!("echo:{echo}"));

    let saved = run(
        home.path(),
        &[
            "connect",
            "home",
            &at_http,
            &at_echo,
            "--address",
            "0.0.0.0",
            "--rate-cap",
            "200000",
            "--save",
        ],
    )
    .await;

    assert!(saved.succeeded, "{saved:?}");
    assert_eq!(
        saved.stdout,
        format!(
            "Saved on this machine the listeners of {url}/home:\n  \
             0.0.0.0:{http}  http\n  \
             0.0.0.0:{echo}  echo\n\
             They send at most 200000 bytes a second to its device.\n"
        )
    );
    // Nobody runs the agent here.
    assert_eq!(
        saved.stderr,
        "No agent runs on this machine, so nothing listens at them yet.\n\
         To run it: zae-tunnel agent run\n"
    );
    TcpStream::connect(("127.0.0.1", http)).await.unwrap_err();
    let status = agent_status(home.path()).await;
    assert!(
        status.ends_with(&format!(
            "Saved on this machine, which it opens when it runs:\n  \
             0.0.0.0:{http}  http of {url}/home, at most 200000 bytes a second\n  \
             0.0.0.0:{echo}  echo of {url}/home, at most 200000 bytes a second\n"
        )),
        "{status}"
    );

    // Saved again, a service's listener moves, and the rest stay.
    let moved = free_port();
    let again = run(
        home.path(),
        &["connect", "home", &format!("http:{moved}"), "--save"],
    )
    .await;
    assert!(again.succeeded, "{again:?}");
    let status = agent_status(home.path()).await;
    assert!(
        status.ends_with(&format!(
            "Saved on this machine, which it opens when it runs:\n  \
             127.0.0.1:{moved}  http of {url}/home\n  \
             0.0.0.0:{echo}  echo of {url}/home, at most 200000 bytes a second\n"
        )),
        "{status}"
    );
}

#[tokio::test]
async fn connect_save_refuses_a_service_with_no_port_of_its_own_and_writes_nothing() {
    let (deployment, home) = signed_in().await;
    home_with(&deployment, &["echo", "http"]);
    let at = format!("http:{}", free_port());
    let before = files(home.path());

    for (arguments, said) in [
        (
            &["connect", "home", "--save"][..],
            "--save saves the services named, each as SERVICE:PORT with a port of its own: \
             name at least one\n",
        ),
        (
            &["connect", "home", &at, "echo", "--save"][..],
            "--save saves a listener at a port of its own, named as SERVICE:PORT, and echo \
             has none\n",
        ),
        (
            &["connect", "home", &at, "http:8", "--save"][..],
            "--save saves one listener of each service, and http is named twice\n",
        ),
    ] {
        let refused = run(home.path(), arguments).await;
        assert!(!refused.succeeded, "{refused:?}");
        assert_eq!(refused.stdout, "");
        assert_eq!(refused.stderr, said);
    }
    // Before the broker was asked.
    assert!(!deployment.state().asked.iter().any(|it| it == "/tunnels"));

    // A service that the tunnel has not, as `connect` refuses it.
    let unknown = run(home.path(), &["connect", "home", &at, "db:5432", "--save"]).await;
    assert!(!unknown.succeeded, "{unknown:?}");
    let url = &*deployment.url;
    assert_eq!(
        unknown.stderr,
        format!("{url}/home has no service named db: its services are echo, http\n")
    );
    assert_eq!(files(home.path()), before);
    let status = agent_status(home.path()).await;
    assert!(!status.contains("Saved on this machine"), "{status}");
}

#[tokio::test]
async fn connect_save_refuses_a_port_that_another_saved_listener_has_and_writes_nothing() {
    let (deployment, home) = signed_in().await;
    home_with(&deployment, &["echo", "http"]);
    let desk =
        json!({"name": "desk", "services": [{"name": "ssh", "host": "127.0.0.1", "port": 22}]});
    deployment.state().tunnels.push(desk);
    let url = &*deployment.url;
    let port = free_port();
    let (echo, http, ssh) = (
        format!("echo:{port}"),
        format!("http:{port}"),
        format!("ssh:{port}"),
    );

    // Two of one command.
    let both = run(home.path(), &["connect", "home", &echo, &http, "--save"]).await;
    assert!(!both.succeeded, "{both:?}");
    assert_eq!(both.stdout, "");
    assert_eq!(
        both.stderr,
        format!("--save saves one listener at each port, and echo and http are both at {port}\n")
    );
    assert!(!home.path().join("listeners.json").exists());

    let saved = run(home.path(), &["connect", "home", &echo, "--save"]).await;
    assert!(saved.succeeded, "{saved:?}");
    let before = files(home.path());
    // At the same address, or at every address of the machine, which holds that one too.
    for address in [None, Some("0.0.0.0")] {
        let mut arguments = vec!["connect", "desk", &ssh, "--save"];
        arguments.extend(address.map(|it| ["--address", it]).into_iter().flatten());
        let taken = run(home.path(), &arguments).await;
        assert!(!taken.succeeded, "{taken:?}");
        assert_eq!(taken.stdout, "");
        assert_eq!(
            taken.stderr,
            format!(
                "127.0.0.1:{port} is the saved listener of echo of {url}/home\n\
                 To forget it first: zae-tunnel disconnect {url}/home echo\n"
            )
        );
        assert_eq!(files(home.path()), before);
    }

    // The listener of the same service moves, and its own port is no other's.
    let moved = run(
        home.path(),
        &["connect", "home", &echo, "--save", "--rate-cap", "1000"],
    )
    .await;
    assert!(moved.succeeded, "{moved:?}");
}

#[tokio::test]
async fn connect_save_through_another_address_of_the_broker_moves_the_same_listener() {
    // One broker, at two addresses that each serve it, signed in to through both.
    let (work, home) = signed_in().await;
    let other = Deployment::start().await;
    let (url, other_url) = (&*work.url, &*other.url);
    work.state().addresses.push(other_url.into());
    other.state().addresses.push(url.into());
    for deployment in [&work, &other] {
        home_with(deployment, &["echo", "http"]);
    }
    assert!(sign_in(home.path(), other_url).await.succeeded);
    let (first, second) = (free_port(), free_port());

    for (tunnel, port) in [
        (format!("{url}/home"), first),
        (format!("{other_url}/home"), second),
    ] {
        let at = format!("echo:{port}");
        let saved = run(home.path(), &["connect", &tunnel, &at, "--save"]).await;
        assert!(saved.succeeded, "{saved:?}");
    }

    let status = agent_status(home.path()).await;
    let saved = status
        .split("Saved on this machine")
        .nth(1)
        .unwrap_or_default();
    assert_eq!(saved.matches("  echo of ").count(), 1, "{status}");
    assert!(saved.contains(&format!(":{second}  echo of ")), "{status}");
}

#[tokio::test]
async fn disconnect_forgets_the_saved_listeners_named_or_all_of_the_tunnel_s() {
    let (deployment, home) = signed_in().await;
    home_with(&deployment, &["echo", "http"]);
    let desk =
        json!({"name": "desk", "services": [{"name": "ssh", "host": "127.0.0.1", "port": 22}]});
    deployment.state().tunnels.push(desk);
    let url = &*deployment.url;
    let (http, echo, ssh) = (free_port(), free_port(), free_port());
    for (tunnel, service, port) in [
        ("home", "http", http),
        ("home", "echo", echo),
        ("desk", "ssh", ssh),
    ] {
        let at = format!("{service}:{port}");
        let saved = run(home.path(), &["connect", tunnel, &at, "--save"]).await;
        assert!(saved.succeeded, "{saved:?}");
    }
    let asked = deployment.state().asked.len();

    let one = run(home.path(), &["disconnect", "home", "echo"]).await;

    assert!(one.succeeded, "{one:?}");
    assert_eq!(
        one.stdout,
        format!(
            "Forgot on this machine the saved listeners of {url}/home:\n  127.0.0.1:{echo}  echo\n"
        )
    );
    let saved = |lines: &[String]| {
        let lines: String = lines.iter().map(|it| format!("  {it}\n")).collect();
        format!("Saved on this machine, which it opens when it runs:\n{lines}")
    };
    let http_line = format!("127.0.0.1:{http}  http of {url}/home");
    let ssh_line = format!("127.0.0.1:{ssh}  ssh of {url}/desk");
    let status = agent_status(home.path()).await;
    assert!(
        status.ends_with(&saved(&[http_line.clone(), ssh_line.clone()])),
        "{status}"
    );

    // What has no saved listener is refused, and nothing is forgotten.
    let misspelt = run(home.path(), &["disconnect", "home", "http", "ehco"]).await;
    assert!(!misspelt.succeeded, "{misspelt:?}");
    assert_eq!(misspelt.stdout, "");
    assert_eq!(
        misspelt.stderr,
        format!("{url}/home has no saved listener of ehco on this machine: it has one of http\n")
    );
    let status = agent_status(home.path()).await;
    assert!(
        status.ends_with(&saved(&[http_line, ssh_line.clone()])),
        "{status}"
    );

    let all = run(home.path(), &["disconnect", &format!("{url}/home")]).await;
    assert!(all.succeeded, "{all:?}");
    assert_eq!(
        all.stdout,
        format!(
            "Forgot on this machine the saved listeners of {url}/home:\n  127.0.0.1:{http}  http\n"
        )
    );
    let status = agent_status(home.path()).await;
    assert!(status.ends_with(&saved(&[ssh_line])), "{status}");
    let none = run(home.path(), &["disconnect", "home"]).await;
    assert!(!none.succeeded, "{none:?}");
    assert_eq!(
        none.stderr,
        format!("{url}/home has no saved listener on this machine\n")
    );
    // The broker is asked nothing.
    assert_eq!(deployment.state().asked.len(), asked);
}

#[tokio::test]
async fn show_says_that_a_sign_in_is_needed_with_the_command_for_a_tunnel_with_a_saved_listener() {
    let (deployment, home) = signed_in().await;
    home_with(&deployment, &["http"]);
    let url = &*deployment.url;
    let at = format!("http:{}", free_port());
    let saved = run(home.path(), &["connect", "home", &at, "--save"]).await;
    assert!(saved.succeeded, "{saved:?}");
    // The sign-in no longer holds, as one that ran out, which the agent's saved listener
    // says too.
    deployment.state().refresh_tokens.clear();

    let shown = run(home.path(), &["show", "home"]).await;

    assert!(!shown.succeeded, "{shown:?}");
    assert_eq!(shown.stdout, "");
    assert!(
        shown.stderr.starts_with("sign-in needed: ")
            && shown
                .stderr
                .ends_with(&format!("\nTo sign in: zae-tunnel auth login {url}\n")),
        "{shown:?}"
    );
}

#[tokio::test]
async fn list_marks_a_service_with_a_saved_listener_here_and_show_gives_its_address() {
    let (deployment, home) = signed_in().await;
    home_with(&deployment, &["echo", "http"]);
    let url = &*deployment.url;
    let http = free_port();
    let at = format!("http:{http}");
    let saved = run(
        home.path(),
        &["connect", "home", &at, "--address", "0.0.0.0", "--save"],
    )
    .await;
    assert!(saved.succeeded, "{saved:?}");

    let listed = run(home.path(), &["list"]).await;

    assert!(listed.succeeded, "{listed:?}");
    assert_eq!(
        listed.stdout,
        format!(
            "* {url}/home  registered on another machine, online\n    echo  127.0.0.1:9000\n    \
             http  127.0.0.1:9001  saved listener at 0.0.0.0:{http}\n\
             \n* the default broker's: named without it, as in home\n"
        )
    );
    let shown = said(home.path(), &["show", "home"]).await;
    assert_eq!(
        shown,
        format!(
            "{url}/home  registered on another machine, online\n  echo  127.0.0.1:9000\n  \
             http  127.0.0.1:9001  saved listener at 0.0.0.0:{http}\n{AT_THE_DEVICE}\n"
        )
    );
    let listed = json(home.path(), &["list", "--json"]).await;
    let services = &listed["tunnels"][0]["services"];
    assert_eq!(services[0]["saved_listener"], json!(null));
    assert_eq!(
        services[1]["saved_listener"],
        json!(format!("0.0.0.0:{http}"))
    );
    let shown = json(home.path(), &["show", "home", "--json"]).await;
    assert_eq!(
        shown["services"][1]["saved_listener"],
        json!(format!("0.0.0.0:{http}"))
    );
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
        .find("\nA tunnel is named [BROKER/]TUNNEL, as in tunnel.example.com/desk.")
        .expect("then names");
    let bare = "A bare name, as desk, is the default broker's. On a machine that nobody is \
                signed in on, it is the one tunnel of that name registered there.";
    let words = help.stdout.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(words.contains(bare), "{help:?}");
    let environment = help
        .stdout
        .find("\nEnvironment:\n")
        .expect("then the environment");
    assert!(tunnels < groups && groups < options && options < names && names < environment);
    for said in [
        "  create ",
        "  delete ",
        "  list ",
        "  show ",
        "  connect ",
        "  disconnect ",
        "  service ",
        "  agent ",
        "  auth ",
        "login, logout, whoami, switch, token",
        "run, install, uninstall, status, set",
        "ZAE_TUNNEL_CONFIG_DIR",
        "ZAE_TUNNEL_BROWSER",
    ] {
        assert!(help.stdout.contains(said), "{said} in {help:?}");
    }
    for gone in [
        "  register ",
        "  registration-code ",
        "  remove ",
        "  unregister ",
        "  run ",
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
    let help = run(home.path(), &["create", "--help"]).await;
    assert!(help.stdout.contains("[TUNNEL]"), "{help:?}");
    assert!(help.stdout.contains("[BROKER/]TUNNEL"), "{help:?}");
    assert!(help.stdout.contains("--here"), "{help:?}");
    let help = run(home.path(), &["delete", "--help"]).await;
    assert!(help.stdout.contains("<TUNNEL>"), "{help:?}");
    assert!(help.stdout.contains("[BROKER/]TUNNEL"), "{help:?}");
    let help = run(home.path(), &["list", "--help"]).await;
    assert!(help.stdout.contains("[BROKER]"), "{help:?}");
    assert!(help.stdout.contains("--json"), "{help:?}");
    let help = run(home.path(), &["show", "--help"]).await;
    assert!(help.stdout.contains("[BROKER/]TUNNEL"), "{help:?}");
    assert!(help.stdout.contains("--json"), "{help:?}");
    let help = run(home.path(), &["connect", "--help"]).await;
    for said in [
        "<TUNNEL> [SERVICE[:PORT]]...",
        "[BROKER/]TUNNEL",
        "every service of the tunnel",
        "--address",
        "--rate-cap",
        "Any program on this machine can use the ports",
        "--save",
    ] {
        assert!(help.stdout.contains(said), "{said} in {help:?}");
    }
    assert!(!help.stdout.contains("--port"), "{help:?}");
    let help = run(home.path(), &["disconnect", "--help"]).await;
    for said in [
        "<TUNNEL> [SERVICE]...",
        "[BROKER/]TUNNEL",
        "every one of the tunnel's",
    ] {
        assert!(help.stdout.contains(said), "{said} in {help:?}");
    }
}
