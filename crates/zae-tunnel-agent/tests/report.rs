//! What the agent reports to the broker, against recorded exchanges.

mod devices;
mod replay;

use std::{
    fs,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use devices::{Device, settings};
use replay::Aws;
use serde_json::{Value, json};
use tokio::{task::JoinSet, time::sleep};
use zae_tunnel_agent::{Event, Settings};

/// The key of Alice in RFC 7748, section 6.1: the private half in base64, and the public
/// half in base64url.
const PRIVATE: &str = "dwdtCnMYpX08FsFyUbJmRd9ML4frwJkqsXf7pR25LCo=";
const PUBLIC: &str = "hSDwCYkwp1R0i33ctD73Wg2_Og0mOBr066SpjqqbTmo";

/// Gives a tunnel that key in place of its own.
fn with_the_key(a_device: &Device, name: &str) {
    let file = a_device
        .home
        .path()
        .join(format!("tunnels/id-of-{name}/registration.json"));
    let mut kept: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    kept["encryption_key"] = json!(PRIVATE);
    fs::write(&file, kept.to_string()).unwrap();
}

#[tokio::test]
async fn the_agent_reports_a_tunnels_key_and_protocols_once_as_its_node() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    let node = a_device.register(&aws, "home").await;
    with_the_key(&a_device, "home");

    a_device.start(&aws);

    aws.until("it reports", |state| !state.asked("POST report").is_empty())
        .await;
    aws.until("many heartbeats", |state| {
        state.asked("UpdateInstanceInformation").len() > 4
    })
    .await;
    a_device.stop().await;
    aws.assert_as_recorded();
    let state = aws.state();
    // An agent that is idle makes no other call of it, before its `ask` has passed.
    let [report] = &state.asked("POST report")[..] else {
        panic!("{:?}", state.asked("POST report"));
    };
    assert_eq!(report.node, node);
    let mut body = report.body.clone();
    // When it was sent, by this machine's clock.
    let sent = body["sent"].take().as_u64().unwrap();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let age = u64::try_from(now.as_millis()).unwrap().checked_sub(sent);
    assert!(age.is_some_and(|age| age < 60_000), "{sent}");
    assert_eq!(
        body,
        json!({
            "tunnel": "id-of-home",
            "public_key": {"kty": "OKP", "crv": "X25519", "x": PUBLIC},
            // The second encryption protocol first: what a session between two ends of
            // this release uses with nothing set (ADR-0003-001, decision 10; spec #310,
            // decision 20).
            "protocols": [
                "Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256",
                "Noise_IK_25519_ChaChaPoly_SHA256",
            ],
            "services": [],
            "sent": null,
        })
    );
}

#[tokio::test]
async fn a_tunnel_reports_its_new_key_once_it_has_another() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.start(&aws);
    aws.until("it reports", |state| !state.asked("POST report").is_empty())
        .await;

    with_the_key(&a_device, "home");

    aws.until("it reports again", |state| {
        state.asked("POST report").len() > 1
    })
    .await;
    a_device.stop().await;
    let state = aws.state();
    let keys = state.asked("POST report").into_iter();
    let keys: Vec<_> = keys.map(|it| it.body["public_key"]["x"].clone()).collect();
    assert_eq!(keys.len(), 2);
    assert_ne!(keys[0], PUBLIC);
    assert_eq!(keys[1], PUBLIC);
}

#[tokio::test]
async fn a_node_that_aws_has_no_heartbeat_of_reports_nothing_yet() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    let failure = json!({"__type": "InternalServerError"});
    aws.refuse("UpdateInstanceInformation", 500, failure);

    a_device.start(&aws);

    aws.until("some heartbeats", |state| {
        state.asked("UpdateInstanceInformation").len() > 5
    })
    .await;
    assert_eq!(aws.state().asked("POST report").len(), 0);
    aws.recover();
    aws.until("it reports", |state| !state.asked("POST report").is_empty())
        .await;
    a_device.stop().await;
}

/// What a broker, and what is before it, can answer that is no success.
fn failures() -> Vec<(u16, Value)> {
    vec![
        (503, json!({"error": "node_unknown", "message": "wait"})),
        (500, json!({"message": "Internal Server Error"})),
        (403, json!({"error": "not_your_tunnel", "message": "no"})),
        (403, json!({"message": "Forbidden"})),
        (404, json!("<p>not here</p>")),
        (204, json!("")),
        (200, json!("no JSON")),
        (200, json!({"lowest_agent_version": 1})),
    ]
}

#[tokio::test]
async fn a_broker_that_fails_is_asked_again_and_takes_no_tunnel_offline() {
    let mut brokers = JoinSet::new();
    for (status, body) in failures() {
        brokers.spawn(a_broker_that_fails(status, body));
    }
    while let Some(broker) = brokers.join_next().await {
        broker.unwrap();
    }
}

async fn a_broker_that_fails(status: u16, body: Value) {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    let node = a_device.register(&aws, "home").await;
    aws.refuse("POST report", status, body.clone());
    let reports = || aws.state().asked("POST report").len();

    a_device.start(&aws);

    a_device
        .until(&aws, "home", |event| *event == Event::Online)
        .await;
    aws.until("a second report", |state| {
        state.asked("POST report").len() > 1
    })
    .await;
    let before = reports();
    sleep(Duration::from_secs(2)).await;
    // The wait grows to 200 ms after a broker that fails, and to 400 ms after one that
    // refuses.
    let more = reports() - before;
    assert!((2..=12).contains(&more), "{status} {body}: {more}");
    assert!(aws.state().online.contains(&node));
    // What its broker says is not AWS's word on the node.
    let roles = aws.state().asked("RequestManagedInstanceRoleToken").len();
    assert_eq!(roles, 1, "{status} {body}");

    let failed = reports();
    aws.recover();
    aws.until("it reports", |state| {
        state.asked("POST report").len() > failed
    })
    .await;
    sleep(Duration::from_millis(500)).await;
    let reported = reports();
    sleep(Duration::from_secs(1)).await;
    assert_eq!(reports(), reported, "{status} {body}");
    a_device.stop().await;
    aws.assert_as_recorded();
    let offline = |event: &Event| matches!(event, Event::Offline(_));
    assert!(!a_device.events("home").iter().any(offline), "{body}");
}

#[tokio::test]
async fn a_broker_that_does_not_answer_keeps_no_tunnel_from_coming_online() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    aws.ignore("POST report");

    a_device.start(&aws);

    a_device
        .until(&aws, "home", |event| *event == Event::Online)
        .await;
    let beats = aws.state().asked("UpdateInstanceInformation").len();
    aws.until("more heartbeats", |state| {
        state.asked("UpdateInstanceInformation").len() > beats + 3
    })
    .await;
    a_device.stop().await;
    assert_eq!(a_device.events("home"), [Event::Online]);
}

/// What the agent tells of its reports.
fn told(a_device: &Device) -> Vec<String> {
    let events = a_device.events("home");
    let events = events.iter().filter(|event| **event != Event::Online);
    events.map(Event::to_string).collect()
}

#[tokio::test]
async fn a_broker_that_refuses_is_told_of_once_and_so_is_its_recovery() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    let refusal = json!({"error": "not_your_tunnel", "message": "not its node"});
    aws.refuse("POST report", 403, refusal);

    a_device.start(&aws);

    aws.until("some reports", |state| state.asked("POST report").len() > 3)
        .await;
    assert_eq!(
        told(&a_device),
        ["not reported to its broker: the broker refuses: not_your_tunnel: not its node"]
    );
    // API Gateway's own.
    aws.refuse("POST report", 403, json!({"message": "Forbidden"}));
    a_device
        .until(&aws, "home", |event| {
            event.to_string().contains("Forbidden")
        })
        .await;
    aws.recover();
    a_device
        .until(&aws, "home", |event| *event == Event::Reported)
        .await;
    a_device.stop().await;
    assert_eq!(
        told(&a_device)[1..],
        [
            "not reported to its broker: the broker refuses: 403: Forbidden",
            "reported to its broker",
        ]
    );
}

#[tokio::test]
async fn a_broker_that_does_not_know_the_node_yet_is_told_of_only_if_that_lasts() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    let unknown = json!({"error": "node_unknown", "message": "not listed"});
    aws.refuse("POST report", 503, unknown);

    let patient = Settings {
        retry: Duration::from_millis(500),
        unreachable: Duration::from_millis(500),
        ..settings()
    };
    a_device.start_on(aws.remote(), patient);

    aws.until("two reports", |state| state.asked("POST report").len() == 2)
        .await;
    sleep(Duration::from_millis(200)).await;
    assert_eq!(told(&a_device), <[String; 0]>::default());
    aws.until("a fifth report", |state| {
        state.asked("POST report").len() == 5
    })
    .await;
    assert_eq!(
        told(&a_device),
        ["not reported to its broker: the broker cannot be reached: answered 503 node_unknown"]
    );
    a_device.stop().await;
}

#[tokio::test]
async fn an_agent_that_is_too_old_says_so_once_and_runs_on() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    aws.accept_from("99.0.0");
    let mut a_device = Device::new();
    let node = a_device.register(&aws, "home").await;

    a_device.start(&aws);

    a_device
        .until(&aws, "home", |event| {
            matches!(event, Event::UpdateNeeded { .. })
        })
        .await;
    let beats = aws.state().asked("UpdateInstanceInformation").len();
    aws.until("more heartbeats", |state| {
        state.asked("UpdateInstanceInformation").len() > beats + 3
    })
    .await;
    assert!(aws.state().online.contains(&node));
    assert_eq!(aws.state().asked("POST report").len(), 1);
    a_device.stop().await;
    let own = env!("CARGO_PKG_VERSION");
    assert_eq!(
        told(&a_device),
        [format!(
            "a newer zae-tunnel is needed: this one is {own}, and its broker accepts 99.0.0 or newer"
        )]
    );
}

/// The construct's default lowest agent version at an issuer outside the deployment,
/// `OUTSIDE_ISSUER_AGENT_VERSION` in `packages/zae-tunnel-cdk/src/broker.ts`: the first
/// release whose agent reads the standard path, which the release's check holds it to
/// (`scripts/ci/release-agent-floor.mjs`, #389).
fn outside_issuer_floor() -> &'static str {
    let construct = include_str!("../../../packages/zae-tunnel-cdk/src/broker.ts");
    construct
        .lines()
        .find_map(|line| {
            line.strip_prefix("const OUTSIDE_ISSUER_AGENT_VERSION = \"")?
                .strip_suffix("\";")
        })
        .expect("the construct declares OUTSIDE_ISSUER_AGENT_VERSION")
}

#[tokio::test]
async fn an_agent_that_is_new_enough_says_nothing_of_it() {
    // This release's agent at its own version and at the construct's floor at an outside
    // issuer, which no release after the first that reads the standard path raises. The
    // last two are no versions, and an agent is not older than those.
    let own = env!("CARGO_PKG_VERSION");
    for lowest in [own, outside_issuer_floor(), "0.0.1", "99", "a newer one"] {
        let aws = Aws::replay(&["register", "online", "report"]).await;
        aws.accept_from(lowest);
        let mut a_device = Device::new();
        a_device.register(&aws, "home").await;

        a_device.start(&aws);

        aws.until("it reports", |state| !state.asked("POST report").is_empty())
            .await;
        sleep(Duration::from_millis(300)).await;
        a_device.stop().await;
        assert_eq!(told(&a_device), <[String; 0]>::default(), "{lowest}");
    }
}
