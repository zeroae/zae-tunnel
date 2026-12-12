//! What the issuer logs of a policy it cannot enforce. Alone in its program, as
//! `tests/log.rs` is, because a subscriber that comes and goes beside other tests misses
//! some of it.
#![cfg(target_os = "linux")]

mod world;

use std::{
    io,
    sync::{Arc, Mutex},
};

use tracing_subscriber::util::SubscriberInitExt;
use world::{
    ALICE, BOB, BROKER, CLIENT, ORGANIZATION, Running,
    browser::{Browser, authorization, parameter},
};
use zae_tunnel_issuer::{Admission, Team, Teams};

#[derive(Clone, Default)]
struct Logged(Arc<Mutex<Vec<u8>>>);

impl io::Write for Logged {
    fn write(&mut self, text: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(text)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A broker whose policy names a team written wrongly.
const MISSPELT: &str = "https://misspelt.example.test";
/// A broker whose policy names an organisation written wrongly.
const ELSEWHERE: &str = "https://elsewhere.example.test";

#[tokio::test]
async fn a_team_missing_or_written_wrongly_refuses_everyone_and_the_log_tells_it_from_a_person_who_is_no_member()
 {
    let logged = Logged::default();
    let writer = logged.clone();
    let _subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing_subscriber::filter::LevelFilter::INFO)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .set_default();
    let issuer = Running::with_github_and(|settings| {
        settings.admissions.push(Admission {
            addresses: vec![MISSPELT.to_owned()],
            organization: ORGANIZATION.to_owned(),
            teams: Teams::Of(vec![Team::named("tunnel-peple")]),
        });
        settings.admissions.push(Admission {
            addresses: vec![ELSEWHERE.to_owned()],
            organization: "zeroae-tset".to_owned(),
            teams: Teams::Of(vec![Team::named(world::TEAM)]),
        });
    })
    .await;

    for (person, resource) in [(ALICE, MISSPELT), (ALICE, ELSEWHERE), (BOB, BROKER)] {
        let browser = Browser {
            issuer: &issuer,
            person,
        };
        let back = browser
            .sign_in(&authorization(CLIENT, Some(resource)))
            .await;
        let back = back.at();
        println!("{person} at {resource}: {:?}", parameter(&back, "error"));
        assert_eq!(parameter(&back, "error").as_deref(), Some("access_denied"));
    }

    let logged = String::from_utf8(logged.0.lock().unwrap().clone()).unwrap();
    println!("{logged}");
    let lines: Vec<&str> = logged.lines().collect();
    let errors: Vec<&&str> = lines.iter().filter(|line| line.contains("ERROR")).collect();
    for (resource, named) in [
        (MISSPELT, "zeroae-test/tunnel-peple"),
        (ELSEWHERE, "zeroae-tset"),
    ] {
        let said = errors.iter().any(|line| {
            line.contains("the broker's policy names what GitHub does not have")
                && line.contains(resource)
                && line.contains(named)
        });
        assert!(said, "no error says {named} of {resource} is missing");
    }
    // A person who is no member is no error of the operator's.
    assert!(
        errors.iter().all(|line| !line.contains(BROKER)),
        "{errors:#?}"
    );
    let bob = lines
        .iter()
        .find(|line| line.contains("refused at sign-in") && line.contains("login=\"bob\""));
    let bob = bob.expect("bob's refusal is logged");
    assert!(
        bob.contains("no member of zeroae-test/tunnel-people"),
        "{bob}"
    );
}
