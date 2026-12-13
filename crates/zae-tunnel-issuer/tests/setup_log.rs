//! What the issuer logs of a registration (#418). Alone in its program, because a
//! subscriber that comes and goes beside other tests misses some of it.
#![cfg(target_os = "linux")]

#[path = "world/registering.rs"]
mod registering;
mod world;

use std::{
    io,
    sync::{Arc, Mutex},
};

use registering::{PARAMETER, SECRET, World, back};
use serde_json::json;
use tracing_subscriber::util::SubscriberInitExt;
use zae_tunnel_issuer::setup;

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

/// At whatever level, through a registration that stores both credentials, one that
/// stores neither and one GitHub does not hand over.
#[tokio::test]
async fn a_registration_logs_no_code_key_secret_or_link() {
    let logged = Logged::default();
    let writer = logged.clone();
    let _subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing_subscriber::filter::LevelFilter::INFO)
        .with_writer(move || writer.clone())
        .set_default();
    let mut secrets = vec![SECRET.to_owned()];

    for failing in [false, true] {
        let world = World::start().await;
        let token = world.link(false).await;
        let (cookie, page) = world.open_link(&token).await;
        let (state, _) = world.form(&page.body);
        secrets.extend([token, cookie.clone(), state.clone()]);
        if failing {
            *world.hub.app.lock().unwrap() = json!({"pem": "-----BEGIN x, not a key"});
            // A parameter that appears while the operator is at GitHub is not written over.
            let ssm = aws_sdk_ssm::Client::new(&world.emulator.config);
            ssm.put_parameter()
                .name(PARAMETER)
                .value("another-app-s-secret")
                .r#type(aws_sdk_ssm::types::ParameterType::SecureString)
                .send()
                .await
                .unwrap();
        }
        world.get(&back("the-code", &state), Some(&cookie)).await;
        secrets.push("the-code".to_owned());
        secrets.extend(world.pem_lines());
        if !failing {
            *world.hub.installation.lock().unwrap() = None;
            let checked = format!("{}?installed", setup::PAGE);
            world.get(&checked, Some(&cookie)).await;
            secrets.extend(world.hub.asked.lock().unwrap().jwts.clone());
        }
    }
    let world = World::start().await;
    let token = world.link(false).await;
    let (cookie, page) = world.open_link(&token).await;
    let (state, _) = world.form(&page.body);
    world.get(&back("lost-code", &state), Some(&cookie)).await;
    secrets.push("lost-code".to_owned());

    let logged = String::from_utf8(logged.0.lock().unwrap().clone()).unwrap();
    println!("{logged}");
    // What the operator reads of each is there.
    for said in [
        "a GitHub App was registered",
        "the App's private key was not imported",
        "the App's client secret was not stored",
        "GitHub did not hand over the App",
    ] {
        assert!(logged.contains(said), "no line says {said}");
    }
    for secret in secrets {
        assert!(!logged.contains(&secret), "{secret}");
    }
}
