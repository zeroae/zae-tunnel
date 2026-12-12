//! The issuer that ships, with the stand-in for GitHub and brokers at it, for the tests of
//! a client in another language: the joined world of `tests/joined/issuer_world.rs`, on
//! loopback with AWS's emulator and no AWS. It runs on Linux alone, where the emulator
//! does, and needs it installed (`scripts/install-aws-emulator.sh`).
//!
//!   cargo run -p zae-tunnel --example issuer
//!
//! It prints one line of JSON, `{"issuer": <its address>, "github": <the stand-in for
//! GitHub's>, "people": {<login>: <id>}, "teams": {<name>: <id>}}`, and then takes one
//! command a line on its standard input, and answers each with one line. A browser is
//! signed in at GitHub as a person where it sends the cookie `github_session` with the
//! person's id to the stand-in for GitHub.
//!
//! - `broker <team>`: a broker at the issuer, which admits the team's members; the answer
//!   is `{"broker": <its address>}`;
//! - `document <address> <redirect>`: a page's client document at `address`, an `https`
//!   one, whose one redirect is `redirect`, served there and listed at the issuer. Every
//!   document is at one origin;
//! - `page <origin>`: a page at `origin` may call the issuer and every broker;
//! - `tunnel <broker> <subject> <name>`: the owner of `subject` has a tunnel `name` there;
//! - `off <team> <person>` and `on <team> <person>`: the person, by id, is taken off a
//!   team, by id, at GitHub, or put on it;
//! - `github <as-github|unavailable|silent>`: how the routes the issuer calls at GitHub
//!   answer;
//! - `heard`: each request the issuer was handed, as JSON: `[{"method", "path", "form",
//!   "status"}]`;
//! - `calls <broker>`: each call that came to the broker with a token, as JSON: `[{"path",
//!   "claims"}]`, with `"refused": <why>` in place of `claims` where the stand-in for API
//!   Gateway refused it.
//!
//! An answer is `ok`, JSON, or `error: <why>`. It exits when its standard input ends.

#[cfg(target_os = "linux")]
#[path = "../tests/joined/issuer_world.rs"]
mod issuer_world;

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("the issuer's joined world runs on Linux alone, where AWS's emulator does");
    std::process::exit(1);
}

#[cfg(target_os = "linux")]
#[tokio::main(flavor = "multi_thread")]
async fn main() {
    use issuer_world::{
        ALICE, BOB, CAROL, DANA, FIRST_TEAM, SECOND_TEAM, SECOND_TEAM_ID, World, issuer::TEAM,
    };
    use serde_json::json;
    use tokio::io::{AsyncBufReadExt, BufReader, stdin};

    let mut world = World::start().await;
    let started = json!({
        "issuer": world.issuer.address,
        "github": world.issuer.github().address,
        "people": {"alice": ALICE, "bob": BOB, "carol": CAROL, "dana": DANA},
        "teams": {TEAM: FIRST_TEAM, SECOND_TEAM: SECOND_TEAM_ID},
    });
    println!("{started}");
    let mut lines = BufReader::new(stdin()).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let answer = command(&mut world, &line).await;
        let answer = answer.unwrap_or_else(|why| format!("error: {why}"));
        println!("{answer}");
    }
}

#[cfg(target_os = "linux")]
async fn command(world: &mut issuer_world::World, line: &str) -> Result<String, String> {
    use issuer_world::issuer::github::Answering;
    use serde_json::json;

    let ok = || Ok("ok".to_owned());
    let number = |word: &str| word.parse::<u64>().map_err(|e| format!("{word}: {e}"));
    let words: Vec<&str> = line.split_whitespace().collect();
    match words.as_slice() {
        ["broker", team] => {
            let broker = world.broker(team).await;
            Ok(json!({"broker": broker.address}).to_string())
        }
        ["document", address, redirect] => {
            world.list_page_document(address, redirect).await;
            ok()
        }
        ["page", origin] => {
            world.page_origin(origin).await;
            ok()
        }
        ["tunnel", broker, subject, name] => {
            let found = world.brokers.iter().find(|it| it.address == *broker);
            found.ok_or("no such broker")?.tunnel(subject, name);
            ok()
        }
        ["off", team, person] => {
            world.take_off(number(team)?, number(person)?);
            ok()
        }
        ["on", team, person] => {
            world.put_on(number(team)?, number(person)?);
            ok()
        }
        ["github", answering] => {
            let answering = match *answering {
                "as-github" => Answering::AsGitHub,
                "unavailable" => Answering::Unavailable,
                "silent" => Answering::Silent,
                other => return Err(format!("no such answering: {other}")),
            };
            world.issuer.github().answering(answering);
            ok()
        }
        ["heard"] => {
            let heard = world.issuer.heard().into_iter().map(|heard| {
                json!({
                    "method": heard.method,
                    "path": heard.path,
                    "form": heard.form,
                    "status": heard.status,
                })
            });
            Ok(serde_json::Value::from_iter(heard).to_string())
        }
        ["calls", broker] => {
            let found = world.brokers.iter().find(|it| it.address == *broker);
            let calls = found.ok_or("no such broker")?.calls();
            let calls = calls.into_iter().map(|call| match call.taken {
                Ok(claims) => json!({"path": call.path, "claims": claims}),
                Err(why) => json!({"path": call.path, "refused": why}),
            });
            Ok(serde_json::Value::from_iter(calls).to_string())
        }
        _ => Err(format!("no such command: {line}")),
    }
}
