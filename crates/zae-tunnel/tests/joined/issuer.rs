//! The command line that ships, at the issuer that ships (ticket #378): the program as a
//! person runs it, the issuer of `crates/zae-tunnel-issuer` on AWS's emulator, the
//! stand-in for GitHub, and brokers behind a stand-in for API Gateway's check, all on
//! loopback with no AWS (`issuer_world.rs`). This is spec #360's decision 48 run again
//! at the production issuer: what the command line's trial showed at the pinned proof
//! (`docs/research/2026-12-12-the-command-line-signs-in-through-rmcp.md`, section 4),
//! by the same steps.
//!
//! What rests on these tests, and what on the live run alone:
//!
//! - here: the issuer admits by team at sign-in and at each renewal, gives a token for
//!   the one broker asked for, refuses a person of another broker's team, revokes at a
//!   sign-out; the command line keeps a sign-in for each broker and sends its refresh
//!   token for that broker alone; and a broker's stand-in for API Gateway takes the
//!   token for its own address alone, by the key the issuer publishes;
//! - in the client's tests against stand-ins (`crates/zae-tunnel-client/tests/sign_in.rs`):
//!   that the command line refuses a token for another broker or of another issuer,
//!   which an issuer that works never gives;
//! - on the live run alone: that API Gateway's own JWT authorizer refuses a token for one
//!   broker at another before the broker's code acts. AWS's emulator verifies no
//!   signature (spec #360, "The emulator's limit"), and the stand-in for it here is ours.

use std::{path::Path, process::Stdio, time::Duration};

use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    process::Command,
    time::timeout,
};

use super::issuer_world::{ALICE, Browser, World};

/// The program with nothing of this process's environment, and a browser that does not
/// exist: each address it would open, a test's [`Browser`] goes to.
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
    let output = timeout(Duration::from_secs(30), output).await;
    let output = output.expect("the program does not end").unwrap();
    Run {
        succeeded: output.status.success(),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

/// `auth login <broker>`, with `browser` going to the address it prints. Gives the run,
/// and the text of the page the browser was left at.
async fn login(home: &Path, broker: &str, browser: &Browser) -> (Run, String) {
    let signed_in = async {
        let mut program = program(home, &["auth", "login", broker]).spawn().unwrap();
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
        let left = browser.go(&address).await;
        let mut rest = lines.into_inner();
        rest.read_to_string(&mut stderr).await.unwrap();
        let output = program.wait_with_output().await.unwrap();
        let run = Run {
            succeeded: output.status.success(),
            stdout: String::from_utf8(output.stdout).unwrap(),
            stderr,
        };
        (run, left.text)
    };
    let signed_in = timeout(Duration::from_secs(30), signed_in).await;
    signed_in.expect("the program does not end")
}

/// What the command line keeps for `broker` in the configuration folder `home`.
fn kept(home: &Path, broker: &str) -> Option<Value> {
    let name = broker.replace("://", "_").replace(':', "-");
    let file = home.join("sign-in").join(format!("{name}.json"));
    let text = std::fs::read_to_string(file).ok()?;
    Some(serde_json::from_str(&text).unwrap())
}

/// The claims of a JWT, unverified.
fn claims(token: &str) -> Value {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let claims = token.trim().split('.').nth(1).unwrap();
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(claims).unwrap()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_command_line_signs_in_lists_renews_and_signs_out_at_the_production_issuer_from_the_brokers_host_alone()
 {
    let world = World::for_the_command_line().await;
    let broker = &world.brokers[0];
    broker.tunnel("github:1001", "desk");
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let document = zae_tunnel_client::COMMAND_LINE_CLIENT_DOCUMENT;

    // From an empty configuration and the broker's host alone.
    let (signed_in, page) = login(home, &broker.address, &world.browser(ALICE)).await;
    assert!(signed_in.succeeded, "{signed_in:?}");
    assert!(page.contains("zae-tunnel has what it needs"), "{page}");
    // As its own client document, which the issuer fetched.
    assert_eq!(world.fetched(document), 1);
    let kept_at_sign_in = kept(home, &broker.address).expect("a sign-in is kept");
    assert_eq!(kept_at_sign_in["client_id"], document);
    assert_eq!(kept_at_sign_in["issuer"], world.issuer.address.as_str());

    // Each run of the program holds no access token, so it renews, and the broker takes
    // the token for its own address.
    let listed = run(home, &["list"]).await;
    assert!(listed.succeeded, "{listed:?}");
    assert!(listed.stdout.contains("desk"), "{listed:?}");
    let calls = broker.calls();
    let taken = calls.last().unwrap().taken.as_ref().unwrap();
    assert_eq!(taken["aud"], broker.address.as_str());
    assert_eq!(taken["sub"], "github:1001");
    assert_eq!(taken["client_id"], document);
    let token = run(home, &["auth", "token"]).await;
    assert!(token.succeeded, "{token:?}");
    assert_eq!(claims(&token.stdout)["aud"], broker.address.as_str());
    let renewals = world.issuer.heard();
    let renewals = renewals
        .iter()
        .filter(|heard| heard.form.get("grant_type").map(String::as_str) == Some("refresh_token"));
    let statuses: Vec<_> = renewals.map(|heard| heard.status).collect();
    assert_eq!(statuses, [200, 200]);

    // Signing out revokes the refresh token at the issuer, which refuses it from then on.
    let refresh_token = kept(home, &broker.address).unwrap()["refresh_token"].clone();
    let signed_out = run(home, &["auth", "logout", &broker.address]).await;
    assert!(signed_out.succeeded, "{signed_out:?}");
    assert_eq!(kept(home, &broker.address), None);
    let left_alone = format!(
        "{} lists no address for a sign-out to come back to, so the browser's sign-in at {} was left as it is",
        broker.address, world.issuer.address,
    );
    assert!(signed_out.stderr.contains(&left_alone), "{signed_out:?}");
    let revoked = world.issuer.heard();
    let revoked = revoked.iter().filter(|heard| heard.path == "/revoke");
    let revoked: Vec<_> = revoked.map(|heard| heard.form["token"].clone()).collect();
    assert_eq!(revoked, [refresh_token.as_str().unwrap()]);
    let form = [
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token.as_str().unwrap()),
        ("client_id", document),
    ];
    let renewed = world.issuer.post("/token", &form).await;
    assert_eq!(renewed.status(), 400);
    let renewed: Value = renewed.json().await.unwrap();
    assert_eq!(renewed["error"], "invalid_grant");
}

#[tokio::test(flavor = "multi_thread")]
async fn while_github_does_not_answer_the_command_line_keeps_its_sign_in_and_off_the_team_it_needs_a_sign_in()
 {
    use super::issuer_world::{FIRST_TEAM, issuer::github::Answering};
    let world = World::for_the_command_line().await;
    let broker = &world.brokers[0];
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let (signed_in, _) = login(home, &broker.address, &world.browser(ALICE)).await;
    assert!(signed_in.succeeded, "{signed_in:?}");

    // GitHub cannot be asked: the renewal fails as the issuer could not answer it, the
    // sign-in is kept, and no browser is sent anywhere.
    let before = kept(home, &broker.address);
    world.issuer.github().answering(Answering::Silent);
    let waiting = run(home, &["auth", "token"]).await;
    assert!(!waiting.succeeded, "{waiting:?}");
    assert_eq!(waiting.stdout, "");
    let unreachable = format!(
        "broker unreachable: the issuer {} could not renew the sign-in, which is kept",
        world.issuer.address,
    );
    assert!(waiting.stderr.contains(&unreachable), "{waiting:?}");
    assert!(!waiting.stderr.contains("open this address"), "{waiting:?}");
    assert_eq!(kept(home, &broker.address), before);

    // It tries again once GitHub answers, with the same sign-in.
    world.issuer.github().answering(Answering::AsGitHub);
    let renewed = run(home, &["auth", "token"]).await;
    assert!(renewed.succeeded, "{renewed:?}");

    // Taken off the team at GitHub: the next renewal is refused, and sign-in is needed.
    world.take_off(FIRST_TEAM, ALICE);
    let removed = run(home, &["auth", "token"]).await;
    assert!(!removed.succeeded, "{removed:?}");
    assert_eq!(removed.stdout, "");
    assert!(removed.stderr.contains("sign-in needed"), "{removed:?}");
    let refused: Vec<_> = world
        .issuer
        .heard()
        .into_iter()
        .map(|heard| heard.status)
        .collect();
    assert_eq!(refused.last(), Some(&400), "{refused:?}");

    // Put back, they sign in again from the host alone.
    world.put_on(FIRST_TEAM, ALICE);
    let (again, _) = login(home, &broker.address, &world.browser(ALICE)).await;
    assert!(again.succeeded, "{again:?}");
    let listed = run(home, &["list"]).await;
    assert!(listed.succeeded, "{listed:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_the_issuer_does_not_admit_reads_who_they_are_and_whom_to_ask() {
    use super::issuer_world::{BOB, CAROL};
    let world = World::for_the_command_line().await;
    let broker = &world.brokers[0];

    // Bob is in the organisation and not on the team; Carol is in neither.
    for (person, login_name) in [(BOB, "bob"), (CAROL, "carol")] {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let (refused, _) = login(home, &broker.address, &world.browser(person)).await;
        assert!(!refused.succeeded, "{refused:?}");
        let why = format!(
            "{login_name} is not admitted to {}; ask its operator",
            broker.address
        );
        assert!(refused.stderr.contains("sign-in needed"), "{refused:?}");
        assert!(refused.stderr.contains(&why), "{refused:?}");
        assert_eq!(kept(home, &broker.address), None);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn two_brokers_on_one_issuer_admit_their_own_teams_and_each_sign_in_is_for_its_own_broker() {
    use super::issuer_world::{DANA, SECOND_TEAM};
    let mut world = World::for_the_command_line().await;
    let first = world.brokers[0].address.clone();
    let second = world.broker(SECOND_TEAM).await.address.clone();
    world.at(&first).tunnel("github:1004", "desk");
    world.at(&second).tunnel("github:1004", "lab");

    // A member of the first broker's team alone gets no token for the second.
    let home = tempfile::tempdir().unwrap();
    let (refused, _) = login(home.path(), &second, &world.browser(ALICE)).await;
    assert!(!refused.succeeded, "{refused:?}");
    let why = format!("alice is not admitted to {second}; ask its operator");
    assert!(refused.stderr.contains(&why), "{refused:?}");
    let given = world.issuer.heard();
    let given = given.iter().filter(|heard| heard.path == "/token");
    assert_eq!(given.count(), 0, "a code was exchanged");

    // A member of both teams signs in to each: two sign-ins, one for each broker.
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    for broker in [&first, &second] {
        let (signed_in, _) = login(home, broker, &world.browser(DANA)).await;
        assert!(signed_in.succeeded, "{signed_in:?}");
    }
    let held = |broker: &str| kept(home, broker).unwrap()["refresh_token"].clone();
    assert_ne!(held(&first), held(&second));

    // Each token the command line takes for a broker names that broker, and the refresh
    // token it sends for one broker is that broker's own.
    for broker in [&first, &second] {
        let sent_before = world.issuer.heard().len();
        let (own, other) = match broker == &first {
            true => (held(&first), held(&second)),
            false => (held(&second), held(&first)),
        };
        let token = run(home, &["auth", "token", broker]).await;
        assert!(token.succeeded, "{token:?}");
        assert_eq!(claims(&token.stdout)["aud"], broker.as_str());
        let sent = world.issuer.heard().split_off(sent_before);
        let sent: Vec<_> = sent
            .iter()
            .filter_map(|heard| heard.form.get("refresh_token"))
            .collect();
        assert_eq!(sent, [own.as_str().unwrap()]);
        assert!(!sent.contains(&&other.as_str().unwrap().to_owned()));
    }
    let listed = run(home, &["list"]).await;
    assert!(listed.succeeded, "{listed:?}");
    assert!(
        listed.stdout.contains("desk") && listed.stdout.contains("lab"),
        "{listed:?}"
    );
    for broker in [&first, &second] {
        let calls = world.at(broker).calls();
        assert!(!calls.is_empty());
        for call in calls {
            let claims = call
                .taken
                .unwrap_or_else(|why| panic!("{broker} refused: {why}"));
            assert_eq!(claims["aud"], broker.as_str());
        }
    }

    // The stand-in for API Gateway at the second broker takes no token of the first's. That
    // API Gateway itself refuses it rests on the live run (module documentation).
    let token = run(home, &["auth", "token", &first]).await.stdout;
    let at_second = reqwest::Client::new()
        .get(format!("{second}/tunnels"))
        .bearer_auth(token.trim())
        .send()
        .await
        .unwrap();
    assert_eq!(at_second.status(), 401);
}
