//! The box's configuration, as a running agent takes it up.

mod boxes;
mod replay;

use std::{fs, num::NonZeroU64, time::Duration};

use boxes::{Box, settings};
use replay::Aws;
use tokio::time::sleep;
use zae_tunnel_agent::{Configuration, Event, Settings};

/// Whose events those of the box are.
const BOX: &str = "this box";

fn rate_cap(number: u64) -> Event {
    Event::RateCap(NonZeroU64::new(number))
}

/// Starts an agent, with the file of this text.
fn start(a_box: &mut Box, aws: &Aws, text: Option<&str>) {
    if let Some(text) = text {
        write(a_box, text);
    }
    let configuration = Configuration::new(a_box.home.path().join("agent.json"));
    let settings = Settings {
        configuration,
        ..settings()
    };
    a_box.start_on(aws.service(), settings);
}

/// Puts a text there at once.
fn write(a_box: &Box, text: &str) {
    let draft = a_box.home.path().join("draft");
    fs::write(&draft, text).unwrap();
    fs::rename(draft, a_box.home.path().join("agent.json")).unwrap();
}

/// Waits for what is told next of the box, and for whether it is told again.
async fn told(a_box: &Box, aws: &Aws, before: &mut usize) -> Vec<Event> {
    aws.until("it is told of", |_| a_box.events(BOX).len() > *before)
        .await;
    // As long as several looks take.
    sleep(Duration::from_millis(300)).await;
    let told = a_box.events(BOX).split_off(*before);
    *before += told.len();
    told
}

#[tokio::test]
async fn a_running_agent_takes_up_what_the_boxs_configuration_says() {
    let aws = Aws::replay(&[]).await;
    let mut a_box = Box::new();
    let mut before = 0;

    start(&mut a_box, &aws, Some(r#"{"rate_cap": 1000000}"#));
    assert_eq!(told(&a_box, &aws, &mut before).await, [rate_cap(1_000_000)]);

    write(&a_box, "{\n  \"rate_cap\": 250000\n}\n");
    assert_eq!(told(&a_box, &aws, &mut before).await, [rate_cap(250_000)]);

    fs::remove_file(a_box.home.path().join("agent.json")).unwrap();
    assert_eq!(
        told(&a_box, &aws, &mut before).await,
        [Event::RateCap(None)]
    );
    a_box.stop().await;
}

/// What a hand leaves in the file that is no configuration.
const BROKEN: [&str; 8] = [
    "",
    "{",
    r#"{"rate_cap": 0}"#,
    r#"{"rate_cap": -1}"#,
    r#"{"rate_cap": 0.5}"#,
    r#"{"rate_cap": "1 MB"}"#,
    r#"{"rate-cap": 1000000}"#,
    "1000000",
];

#[tokio::test]
async fn a_configuration_that_cannot_be_read_is_told_of_once_and_the_last_good_one_holds() {
    let aws = Aws::replay(&[]).await;
    let mut a_box = Box::new();
    let mut before = 0;
    start(&mut a_box, &aws, Some(r#"{"rate_cap": 1000000}"#));
    assert_eq!(told(&a_box, &aws, &mut before).await, [rate_cap(1_000_000)]);

    for text in BROKEN {
        write(&a_box, text);
        let told = told(&a_box, &aws, &mut before).await;
        let [Event::ConfigurationUnreadable(why)] = &told[..] else {
            panic!("{text}: {told:?}");
        };
        assert!(why.contains("agent.json: "), "{why}");
    }

    // The cap did not change meanwhile.
    write(&a_box, r#"{"rate_cap": 1000000}"#);
    let read = [Event::ConfigurationRead];
    assert_eq!(told(&a_box, &aws, &mut before).await, read);
    write(&a_box, "");
    told(&a_box, &aws, &mut before).await;
    write(&a_box, "{}");
    let read = [Event::ConfigurationRead, Event::RateCap(None)];
    assert_eq!(told(&a_box, &aws, &mut before).await, read);
    a_box.stop().await;
}

#[tokio::test]
async fn an_agent_with_no_configuration_has_no_cap_and_says_nothing_of_it() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_box = Box::new();
    a_box.register(&aws, "home").await;

    start(&mut a_box, &aws, None);

    a_box
        .until(&aws, "home", |event| *event == Event::Online)
        .await;
    a_box.stop().await;
    assert_eq!(a_box.events(BOX), []);
}
