//! What a device requires of its tunnels' encryption, and what the agent reports of it,
//! against recorded exchanges (ADR-0003-001, decision 9; spec #310, decisions 11, 12 and 17).

mod devices;
mod replay;

use std::{fs, path::PathBuf, time::Duration};

use devices::{Device, settings};
use replay::Aws;
use serde_json::{Value, json};
use tokio::time::{Instant, sleep};
use zae_tunnel_agent::{Encryption, Event, OwnListError};

const FIRST: &str = "Noise_IK_25519_ChaChaPoly_SHA256";
const SECOND: &str = "Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256";

/// The protocols of each report that the broker was sent.
fn reported(aws: &Aws) -> Vec<Value> {
    let state = aws.state();
    let reports = state.asked("POST report").into_iter();
    reports.map(|it| it.body["protocols"].clone()).collect()
}

async fn until_reported(aws: &Aws, protocols: Value) {
    aws.until(&format!("it reports {protocols}"), |state| {
        let reports = state.asked("POST report");
        let last = reports.last();
        last.is_some_and(|it| it.body["protocols"] == protocols)
    })
    .await;
}

fn file(a_device: &Device, name: &str) -> PathBuf {
    let tunnels = a_device.home.path().join("tunnels");
    tunnels.join(format!("id-of-{name}/services.json"))
}

/// The file of what the tunnel requires of its sessions' encryption, beside its list.
fn encryption_file(a_device: &Device, name: &str) -> PathBuf {
    file(a_device, name).with_file_name("encryption.json")
}

#[tokio::test]
async fn a_tunnel_nobody_set_is_any_and_one_set_to_hybrid_reports_the_second_protocol_alone_soon() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    assert_eq!(
        a_device.list("home").read_encryption().unwrap(),
        Encryption::Any
    );
    a_device.start(&aws);
    until_reported(&aws, json!([SECOND, FIRST])).await;

    let set = Instant::now();
    let before = a_device.list("home").set_encryption(Encryption::Hybrid);
    assert_eq!(before.unwrap(), Encryption::Any);
    until_reported(&aws, json!([SECOND])).await;
    // Within a few of the agent's looks, which take 50 ms here.
    assert!(set.elapsed() < settings().look * 20, "{:?}", set.elapsed());
    let hybrid = Event::Encryption(Encryption::Hybrid);
    a_device.until(&aws, "home", |event| *event == hybrid).await;
    a_device
        .list("home")
        .set_encryption(Encryption::Any)
        .unwrap();
    until_reported(&aws, json!([SECOND, FIRST])).await;
    let any = Event::Encryption(Encryption::Any);
    a_device.until(&aws, "home", |event| *event == any).await;
    a_device.stop().await;
    aws.assert_as_recorded();

    assert_eq!(
        reported(&aws),
        [
            json!([SECOND, FIRST]),
            json!([SECOND]),
            json!([SECOND, FIRST])
        ]
    );
    let told = a_device.events("home");
    let told: Vec<_> = told
        .iter()
        .filter(|it| **it == hybrid || **it == any)
        .collect();
    assert_eq!(told, [&hybrid, &any]);
    assert_eq!(
        hybrid.to_string(),
        "requires the hybrid key exchange of every session with the tunnel layer, as its broker now knows; a plain session has no encryption, whatever it requires"
    );
}

#[tokio::test]
async fn an_agent_that_starts_on_a_tunnel_set_to_hybrid_reports_the_second_protocol_alone() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device
        .list("home")
        .set_encryption(Encryption::Hybrid)
        .unwrap();

    a_device.start(&aws);

    until_reported(&aws, json!([SECOND])).await;
    let hybrid = Event::Encryption(Encryption::Hybrid);
    a_device.until(&aws, "home", |event| *event == hybrid).await;
    a_device.stop().await;
    aws.assert_as_recorded();
    assert_eq!(reported(&aws), [json!([SECOND])]);
}

#[tokio::test]
async fn the_broker_is_told_nothing_of_the_setting_but_the_list_of_protocols() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.add("home", "web", "8080");
    // All that a broker could say of it, in all that it answers.
    let answer = json!({
        "lowest_agent_version": "0.0.1",
        "encryption": "any",
        "protocols": [FIRST],
    });
    aws.refuse("POST report", 200, answer);
    a_device
        .list("home")
        .set_encryption(Encryption::Hybrid)
        .unwrap();

    a_device.start(&aws);
    until_reported(&aws, json!([SECOND])).await;
    a_device.add("home", "db", "5432");
    aws.until("it reports again", |state| {
        state.asked("POST report").len() > 1
    })
    .await;
    a_device.stop().await;

    assert_eq!(
        a_device.list("home").read_encryption().unwrap(),
        Encryption::Hybrid
    );
    for report in aws.state().asked("POST report") {
        let keys: Vec<_> = report.body.as_object().unwrap().keys().cloned().collect();
        let expected = ["protocols", "public_key", "sent", "services", "tunnel"];
        assert_eq!(keys, expected, "{}", report.body);
        assert_eq!(report.body["protocols"], json!([SECOND]));
        let said = report.body.to_string();
        assert!(
            !said.contains("hybrid") && !said.contains("encryption"),
            "{said}"
        );
    }
}

#[tokio::test]
async fn a_setting_that_cannot_be_read_is_not_written_over_and_the_last_one_read_holds() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.add("home", "web", "8080");
    a_device
        .list("home")
        .set_encryption(Encryption::Hybrid)
        .unwrap();
    a_device.start(&aws);
    until_reported(&aws, json!([SECOND])).await;
    let good = fs::read_to_string(encryption_file(&a_device, "home")).unwrap();
    assert!(good.contains(r#""encryption":"hybrid""#), "{good}");

    // As a hand that edits it leaves it.
    let broken = good.replace(r#""hybrid""#, r#""post-quantum""#);
    let before = a_device.events("home").len();
    fs::write(encryption_file(&a_device, "home"), &broken).unwrap();
    aws.until("it is told of", |_| a_device.events("home").len() > before)
        .await;
    // For as long as several looks take.
    sleep(Duration::from_millis(300)).await;

    let told = &a_device.events("home")[before..];
    assert!(matches!(told, [Event::ServicesUnreadable(_)]), "{told:?}");
    assert!(
        told[0].to_string().starts_with(
            "serves the services it had, if any, and requires of their encryption what it did, or the hybrid key exchange where it had read none: "
        ),
        "{}",
        told[0]
    );
    let list = a_device.list("home");
    for change in [list.set_encryption(Encryption::Any), list.read_encryption()] {
        assert!(
            matches!(change, Err(OwnListError::EncryptionUnreadable(_))),
            "{change:?}"
        );
    }
    assert_eq!(
        fs::read_to_string(encryption_file(&a_device, "home")).unwrap(),
        broken
    );
    // It was never reported as another.
    assert!(reported(&aws).iter().all(|it| *it == json!([SECOND])));

    fs::write(encryption_file(&a_device, "home"), &good).unwrap();
    a_device
        .until(&aws, "home", |event| *event == Event::ServicesRead)
        .await;
    a_device.stop().await;
    assert!(reported(&aws).iter().all(|it| *it == json!([SECOND])));
}

/// Before it reads a list, an agent requires the hybrid key exchange of its tunnel, and
/// tells the broker so: it serves nothing either way (#324).
#[tokio::test]
async fn an_agent_that_starts_on_a_list_that_cannot_be_read_requires_the_hybrid_key_exchange() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    fs::write(file(&a_device, "home"), "{").unwrap();

    a_device.start(&aws);

    until_reported(&aws, json!([SECOND])).await;
    let hybrid = Event::Encryption(Encryption::Hybrid);
    a_device.until(&aws, "home", |event| *event == hybrid).await;
    let told = a_device.events("home");
    let unreadable = told
        .iter()
        .find(|it| matches!(it, Event::ServicesUnreadable(_)));
    let unreadable = unreadable.expect("it says so").to_string();
    assert!(
        unreadable.starts_with(
            "serves the services it had, if any, and requires of their encryption what it \
             did, or the hybrid key exchange where it had read none: "
        ),
        "{unreadable}"
    );

    // As a tunnel nobody set has none, which is `any`.
    fs::remove_file(file(&a_device, "home")).unwrap();
    until_reported(&aws, json!([SECOND, FIRST])).await;
    let any = Event::Encryption(Encryption::Any);
    a_device.until(&aws, "home", |event| *event == any).await;
    a_device.stop().await;
    aws.assert_as_recorded();
    assert_eq!(reported(&aws), [json!([SECOND]), json!([SECOND, FIRST])]);
}

/// What a `zae-tunnel` older than 0.2.0 writes of a list it read, as `service add` does: the
/// keys its release knew (`Kept` in `crates/zae-tunnel-agent/src/services.rs` at `v0.1.1`),
/// and no other.
fn rewritten_by_0_1(a_device: &Device, name: &str) {
    let file = file(a_device, name);
    let read: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    let mut known = serde_json::Map::new();
    for key in ["services", "plain", "allowed"] {
        if let Some(value) = read.get(key) {
            known.insert(key.to_owned(), value.clone());
        }
    }
    fs::write(&file, Value::Object(known).to_string()).unwrap();
}

/// A device that went back to a release before 0.2.0 for a while, and changed the tunnel's
/// services with it, keeps the setting for when it comes forward again (#324).
#[tokio::test]
async fn a_release_before_0_2_0_that_rewrites_the_list_leaves_the_setting_as_it_was() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.add("home", "web", "8080");
    a_device
        .list("home")
        .set_encryption(Encryption::Hybrid)
        .unwrap();

    rewritten_by_0_1(&a_device, "home");

    assert_eq!(
        a_device.list("home").read_encryption().unwrap(),
        Encryption::Hybrid
    );
    a_device.start(&aws);
    until_reported(&aws, json!([SECOND])).await;
    rewritten_by_0_1(&a_device, "home");
    // For as long as several looks take.
    sleep(settings().look * 6).await;
    a_device.stop().await;
    assert!(reported(&aws).iter().all(|it| *it == json!([SECOND])));
    let any = Event::Encryption(Encryption::Any);
    assert!(!a_device.events("home").contains(&any));
}
