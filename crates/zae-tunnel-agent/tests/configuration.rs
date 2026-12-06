//! The device's configuration, as a running agent takes it up.

mod devices;
mod replay;

use std::{fs, num::NonZeroU64, time::Duration};

use devices::{Device, settings};
use replay::Aws;
use tokio::time::sleep;
use zae_tunnel_agent::{Configuration, Event, Settings};

/// Whose events those of the device are.
const MACHINE: &str = "this machine";

fn rate_cap(number: u64) -> Event {
    Event::RateCap(NonZeroU64::new(number))
}

/// Starts an agent, with the file of this text.
fn start(a_device: &mut Device, aws: &Aws, text: Option<&str>) {
    if let Some(text) = text {
        write(a_device, text);
    }
    let configuration = Configuration::new(a_device.home.path().join("agent.json"));
    let settings = Settings {
        configuration,
        ..settings()
    };
    a_device.start_on(aws.remote(), settings);
}

/// Puts a text there at once.
fn write(a_device: &Device, text: &str) {
    let draft = a_device.home.path().join("draft");
    fs::write(&draft, text).unwrap();
    fs::rename(draft, a_device.home.path().join("agent.json")).unwrap();
}

/// Waits for what is told next of this machine, and for whether it is told again.
async fn told(a_device: &Device, aws: &Aws, before: &mut usize) -> Vec<Event> {
    aws.until("it is told of", |_| {
        a_device.events(MACHINE).len() > *before
    })
    .await;
    // As long as several looks take.
    sleep(Duration::from_millis(300)).await;
    let told = a_device.events(MACHINE).split_off(*before);
    *before += told.len();
    told
}

#[tokio::test]
async fn a_running_agent_takes_up_what_the_machines_configuration_says() {
    let aws = Aws::replay(&[]).await;
    let mut a_device = Device::new();
    let mut before = 0;

    start(&mut a_device, &aws, Some(r#"{"rate_cap": 1000000}"#));
    assert_eq!(
        told(&a_device, &aws, &mut before).await,
        [rate_cap(1_000_000)]
    );

    write(&a_device, "{\n  \"rate_cap\": 250000\n}\n");
    assert_eq!(
        told(&a_device, &aws, &mut before).await,
        [rate_cap(250_000)]
    );

    fs::remove_file(a_device.home.path().join("agent.json")).unwrap();
    assert_eq!(
        told(&a_device, &aws, &mut before).await,
        [Event::RateCap(None)]
    );
    a_device.stop().await;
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
    let mut a_device = Device::new();
    let mut before = 0;
    start(&mut a_device, &aws, Some(r#"{"rate_cap": 1000000}"#));
    assert_eq!(
        told(&a_device, &aws, &mut before).await,
        [rate_cap(1_000_000)]
    );

    for text in BROKEN {
        write(&a_device, text);
        let told = told(&a_device, &aws, &mut before).await;
        let [Event::ConfigurationUnreadable(why)] = &told[..] else {
            panic!("{text}: {told:?}");
        };
        assert!(why.contains("agent.json: "), "{why}");
    }

    // The cap did not change meanwhile.
    write(&a_device, r#"{"rate_cap": 1000000}"#);
    let read = [Event::ConfigurationRead];
    assert_eq!(told(&a_device, &aws, &mut before).await, read);
    write(&a_device, "");
    told(&a_device, &aws, &mut before).await;
    write(&a_device, "{}");
    let read = [Event::ConfigurationRead, Event::RateCap(None)];
    assert_eq!(told(&a_device, &aws, &mut before).await, read);
    a_device.stop().await;
}

#[tokio::test]
async fn an_agent_with_no_configuration_has_no_cap_and_says_nothing_of_it() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;

    start(&mut a_device, &aws, None);

    a_device
        .until(&aws, "home", |event| *event == Event::Online)
        .await;
    a_device.stop().await;
    assert_eq!(a_device.events(MACHINE), []);
}
