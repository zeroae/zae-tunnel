//! What the issuer logs of a sign-in. Alone in its program, because a subscriber that
//! comes and goes beside other tests misses some of it.
#![cfg(target_os = "linux")]

mod world;

use std::{
    io,
    sync::{Arc, Mutex},
};

use tracing_subscriber::util::SubscriberInitExt;
use world::{
    ALICE, BOB, BROKER, CLIENT, Running,
    browser::{Browser, authorization, exchange, parameter},
};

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

/// Whatever level the Lambda's owner sets for its logs.
#[tokio::test]
async fn a_sign_in_logs_the_person_s_github_id_and_login_and_no_key_token_or_secret() {
    let logged = Logged::default();
    let writer = logged.clone();
    let _subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing_subscriber::filter::LevelFilter::TRACE)
        .with_writer(move || writer.clone())
        .set_default();
    let issuer = Running::with_github().await;
    let mut secrets = Vec::new();

    let alice = Browser {
        issuer: &issuer,
        person: ALICE,
    };
    let github = alice
        .to_github(&authorization(CLIENT, Some(BROKER)))
        .await
        .ok()
        .unwrap();
    secrets.push(github.cookie.split_once('=').unwrap().1.to_owned());
    secrets.push(parameter(&github.back, "state").unwrap());
    let back = alice.back(&github.back, Some(&github.cookie)).await.at();
    let code = parameter(&back, "code").unwrap();
    let (_, tokens) = exchange(&issuer, &code).await;
    secrets.push(code);
    for token in ["access_token", "refresh_token"] {
        secrets.push(tokens[token].as_str().unwrap().to_owned());
    }
    let bob = Browser {
        issuer: &issuer,
        person: BOB,
    };
    bob.sign_in(&authorization(CLIENT, Some(BROKER))).await.at();
    // A code for a person's token, the person's token, and the installation's token.
    secrets.extend(issuer.github().world().given.clone());
    secrets.push("the-app-s-client-secret".to_owned());

    let logged = String::from_utf8(logged.0.lock().unwrap().clone()).unwrap();
    println!("{logged}");
    let lines: Vec<&str> = logged.lines().collect();
    for (id, login, what) in [
        (ALICE, "alice", "admitted at sign-in"),
        (BOB, "bob", "refused at sign-in"),
    ] {
        let line = lines.iter().find(|line| line.contains(what));
        let line = line.unwrap_or_else(|| panic!("no line says {what}"));
        assert!(line.contains(&format!("id={id}")), "{line}");
        assert!(line.contains(&format!("login=\"{login}\"")), "{line}");
    }
    let line = lines
        .iter()
        .find(|line| line.contains("admitted at a code exchange"));
    let line = line.expect("no line says admitted at a code exchange");
    assert!(line.contains("login=\"alice\""), "{line}");
    for secret in &secrets {
        assert!(!logged.contains(secret.as_str()), "the log holds {secret}");
    }
    // Every JWT, the App's proof among them, and any private key.
    for mark in ["eyJ", "PRIVATE KEY"] {
        assert!(!logged.contains(mark), "the log holds {mark}");
    }
}
