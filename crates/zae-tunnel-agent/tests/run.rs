//! The agent, against recorded exchanges.

mod replay;

use std::{
    fs,
    sync::{Arc, Mutex},
    time::Duration,
};

use replay::{Aws, Inner, code};
use serde_json::json;
use tempfile::TempDir;
use tokio::{sync::oneshot, task::JoinHandle, time::timeout};
use zae_tunnel_agent::{Error, Event, Lock, Settings, Tunnels, recording::Recorder, register, run};

/// The agent's own, but for how long it waits.
fn settings() -> Settings {
    Settings {
        look: Duration::from_millis(50),
        heartbeat: Duration::from_millis(300),
        quiet: Duration::from_secs(20),
        patience: Duration::from_secs(20),
        retry: Duration::from_millis(20),
        unreachable: Duration::from_millis(200),
        refused: Duration::from_millis(400),
        settle: Duration::from_millis(50),
    }
}

/// One that soon asks whether a silent channel is there.
fn impatient() -> Settings {
    Settings {
        quiet: Duration::from_millis(300),
        patience: Duration::from_millis(1500),
        ..settings()
    }
}

/// A box, and the agent that runs on it.
struct Box {
    home: TempDir,
    tunnels: Tunnels,
    events: Arc<Mutex<Vec<(String, Event)>>>,
    running: Option<(oneshot::Sender<()>, JoinHandle<()>)>,
}

impl Box {
    fn new() -> Box {
        let home = tempfile::tempdir().unwrap();
        Box {
            tunnels: Tunnels::new(home.path().join("tunnels")),
            home,
            events: Arc::default(),
            running: None,
        }
    }

    /// Registers a tunnel, and gives its node's id.
    async fn register(&self, aws: &Aws, name: &str) -> String {
        let code = code(&format!("id-of-{name}"), name);
        let registration = register(&code, &self.tunnels, &aws.service()).await;
        registration.unwrap().instance_id
    }

    fn start(&mut self, aws: &Aws) {
        self.start_on(aws.service(), settings());
    }

    fn start_on(&mut self, service: zae_tunnel_agent::Service, settings: Settings) {
        let events = self.events.clone();
        let report = Arc::new(move |name: &str, event: &Event| {
            events
                .lock()
                .unwrap()
                .push((name.to_owned(), event.clone()));
        });
        let (stop, stopped) = oneshot::channel();
        let tunnels = self.tunnels.clone();
        let running = tokio::spawn(async move {
            let stopped = async { drop(stopped.await) };
            run(&tunnels, &service, &settings, report, stopped).await;
        });
        self.running = Some((stop, running));
    }

    /// Stops the agent, which ends by itself.
    async fn stop(&mut self) {
        let (stop, running) = self.running.take().unwrap();
        stop.send(()).unwrap();
        let ended = timeout(Duration::from_secs(5), running).await;
        ended.expect("the agent does not end").unwrap();
    }

    fn events(&self, name: &str) -> Vec<Event> {
        let events = self.events.lock().unwrap();
        let of = events.iter().filter(|(of, _)| of == name);
        of.map(|(_, event)| event.clone()).collect()
    }

    async fn until(&self, aws: &Aws, name: &str, event: impl Fn(&Event) -> bool) {
        let events = || self.events(name);
        aws.until(&format!("{name}'s event"), |_| events().iter().any(&event))
            .await;
    }
}

fn is_online(node: &str) -> impl Fn(&Inner) -> bool {
    move |state| state.online.contains(node)
}

#[tokio::test]
async fn a_node_is_online_while_the_agent_runs_and_offline_after_it_stops() {
    let aws = Aws::replay(&["register", "online"]).await;
    let mut a_box = Box::new();
    let node = a_box.register(&aws, "home").await;

    a_box.start(&aws);
    a_box
        .until(&aws, "home", |event| *event == Event::Online)
        .await;
    aws.until("the node is online", is_online(&node)).await;
    a_box.stop().await;

    aws.until("the channel closes", |state| state.online.is_empty())
        .await;
    aws.assert_as_recorded();
    assert_eq!(aws.state().goodbyes, 1);
    assert_eq!(a_box.events("home"), [Event::Online]);
    // The channel is there before its token is asked for.
    let asked: Vec<_> = aws.state().asked.iter().map(|it| it.what.clone()).collect();
    let at = |what| asked.iter().position(|it| it == what).unwrap();
    assert!(
        at("GET control-channel") < at("POST control-channel"),
        "{asked:?}"
    );
    let beat = aws.state().asked("UpdateInstanceInformation")[0]
        .body
        .clone();
    let pinned = fs::read_to_string("../../upstream/aws-agent/version.txt").unwrap();
    assert_eq!(beat["AgentName"], "zae-tunnel-agent");
    assert_eq!(beat["AgentVersion"], pinned.trim());
}

#[tokio::test]
async fn one_process_runs_every_tunnel_and_takes_up_one_that_is_registered_meanwhile() {
    let aws = Aws::replay(&["register", "online"]).await;
    let mut a_box = Box::new();
    let first = a_box.register(&aws, "first").await;
    a_box.start(&aws);
    a_box
        .until(&aws, "first", |event| *event == Event::Online)
        .await;

    let second = a_box.register(&aws, "second").await;
    a_box
        .until(&aws, "second", |event| *event == Event::Online)
        .await;

    aws.until("both are online", |state| {
        [&first, &second]
            .iter()
            .all(|node| state.online.contains(*node))
    })
    .await;
    assert_eq!(a_box.events("first"), [Event::Online]);
    a_box.stop().await;
    aws.until("both close", |state| state.goodbyes == 2).await;
    aws.assert_as_recorded();
}

#[tokio::test]
async fn a_tunnel_whose_registration_is_removed_goes_offline() {
    let aws = Aws::replay(&["register", "online"]).await;
    let mut a_box = Box::new();
    let first = a_box.register(&aws, "first").await;
    a_box.register(&aws, "second").await;
    a_box.start(&aws);
    aws.until("both are online", |state| state.online.len() == 2)
        .await;

    fs::remove_dir_all(a_box.home.path().join("tunnels/id-of-second")).unwrap();

    aws.until("the second closes", |state| state.goodbyes == 1)
        .await;
    assert_eq!(aws.state().online, [first].into());
    assert_eq!(a_box.events("second").last(), Some(&Event::Removed));
    a_box.stop().await;
}

#[tokio::test]
async fn a_session_is_closed() {
    let aws = Aws::replay(&["register", "session"]).await;
    let mut a_box = Box::new();
    a_box.register(&aws, "home").await;

    a_box.start(&aws);

    let closed = Event::SessionClosed("Standard_Stream".into());
    a_box.until(&aws, "home", |event| *event == closed).await;
    aws.until("it is said", |state| {
        state.sessions.values().any(|said| said.len() == 3)
    })
    .await;
    a_box.stop().await;
    aws.assert_as_recorded();
    let sessions = aws.state().sessions.clone();
    assert_eq!(sessions.len(), 1);
    for said in sessions.values() {
        assert_eq!(*said, ["open", "Connected", "Terminating"]);
    }
}

#[tokio::test]
async fn every_kind_of_session_is_closed_once_each() {
    let aws = Aws::replay(&["register", "session"]).await;
    let mut a_box = Box::new();
    a_box.register(&aws, "home").await;
    a_box.start(&aws);
    a_box
        .until(&aws, "home", |event| *event == Event::Online)
        .await;

    // Some are said again, as when the first went unnoticed.
    for id in ["a@example.com-1", "a@example.com-2", "a@example.com-1"] {
        aws.start_session(id, "Port");
    }
    aws.start_session("a@example.com-3", "InteractiveCommands");

    for id in 1..=3 {
        let id = format!("a@example.com-{id}");
        aws.until(&id, |state| {
            state.sessions.get(&id).is_some_and(|said| said.len() == 3)
        })
        .await;
    }
    let ports = |event: &&Event| **event == Event::SessionClosed("Port".into());
    aws.until("both are told of", |_| {
        a_box.events("home").iter().filter(ports).count() == 2
    })
    .await;
    a_box.stop().await;
    let opened = aws.state().asked("GET data-channel").len();
    // The recording's own is one more.
    assert_eq!(opened, 4);
}

#[tokio::test]
async fn a_session_is_closed_after_a_call_that_fails_and_one_that_cannot_be_is_told_of() {
    let aws = Aws::replay(&["register", "session"]).await;
    let mut a_box = Box::new();
    a_box.register(&aws, "home").await;
    aws.refuse("POST data-channel", 500, json!({}));
    a_box.start(&aws);
    aws.until("it is tried", |state| {
        !state.asked("POST data-channel").is_empty()
    })
    .await;
    aws.recover();
    let closed = Event::SessionClosed("Standard_Stream".into());
    a_box.until(&aws, "home", |event| *event == closed).await;

    aws.refuse("POST data-channel", 400, json!({"message": "no"}));
    aws.start_session("a@example.com-1", "Port");
    let refused = Error::Refused {
        kind: "400".into(),
        message: "no".into(),
    };
    let not_closed = Event::SessionNotClosed(refused);
    a_box
        .until(&aws, "home", |event| *event == not_closed)
        .await;
    // The tunnel is none the worse for it.
    aws.until("it is online", |state| state.online.len() == 1)
        .await;
    a_box.stop().await;
}

#[tokio::test]
async fn what_the_agent_does_not_act_on_is_told_of_and_not_answered() {
    let aws = Aws::replay(&["register", "online"]).await;
    let mut a_box = Box::new();
    a_box.register(&aws, "home").await;
    aws.ask_for_another_key();
    a_box.start(&aws);
    a_box
        .until(&aws, "home", |event| *event == Event::Online)
        .await;

    aws.say("agent_job", json!({"content": "{}"}));
    aws.say("interactive_shell", json!({"content": "not JSON"}));

    let ignored = |kind: &str| Event::Ignored(kind.into());
    for event in [ignored("agent_job"), ignored("an unreadable message")] {
        a_box.until(&aws, "home", |it| *it == event).await;
    }
    aws.until("many heartbeats", |state| {
        state.asked("UpdateInstanceInformation").len() > 4
    })
    .await;
    a_box.stop().await;
    // An answer would be no frame that was recorded.
    aws.assert_as_recorded();
    let events = a_box.events("home");
    let asked = events.iter().filter(|it| **it == Event::KeyRotationAsked);
    assert_eq!(asked.count(), 1, "{events:?}");
}

#[tokio::test]
async fn a_lost_control_channel_comes_back() {
    let aws = Aws::replay(&["register", "online"]).await;
    let mut a_box = Box::new();
    let node = a_box.register(&aws, "home").await;
    a_box.start_on(aws.service(), impatient());
    a_box
        .until(&aws, "home", |event| *event == Event::Online)
        .await;

    for lost in 1..=3 {
        aws.drop_channels();
        aws.until("it is open again", |state| {
            state.asked("GET control-channel").len() > lost && is_online(&node)(state)
        })
        .await;
    }

    // And one whose other end is gone with no word.
    let opened = aws.state().asked("GET control-channel").len();
    aws.hang_channels();
    aws.until("it is open again", |state| {
        state.asked("GET control-channel").len() > opened && is_online(&node)(state)
    })
    .await;
    aws.until("it is told of", |_| {
        a_box.events("home").last() == Some(&Event::Online)
    })
    .await;
    let silent = Error::Unreachable("the control channel is silent".into());
    assert!(a_box.events("home").contains(&Event::Offline(silent)));
    a_box.stop().await;
    aws.assert_as_recorded();
}

#[tokio::test]
async fn a_channel_that_is_there_stays_open_though_nothing_is_said() {
    let aws = Aws::replay(&["register", "online"]).await;
    let mut a_box = Box::new();
    a_box.register(&aws, "home").await;
    a_box.start_on(aws.service(), impatient());
    a_box
        .until(&aws, "home", |event| *event == Event::Online)
        .await;

    tokio::time::sleep(Duration::from_secs(3)).await;

    assert_eq!(aws.state().asked("GET control-channel").len(), 1);
    assert_eq!(a_box.events("home"), [Event::Online]);
    a_box.stop().await;
}

#[tokio::test]
async fn a_service_that_fails_is_asked_again_until_it_answers() {
    for (what, status, body) in [
        ("RequestManagedInstanceRoleToken", 500, json!({})),
        ("UpdateInstanceInformation", 503, json!({})),
        (
            "UpdateInstanceInformation",
            400,
            json!({"__type": "InvalidInstanceId", "message": "no"}),
        ),
        ("GET control-channel", 403, json!({})),
        ("POST control-channel", 502, json!({})),
    ] {
        let aws = Aws::replay(&["register", "online"]).await;
        let mut a_box = Box::new();
        let node = a_box.register(&aws, "home").await;
        aws.refuse(what, status, body);
        a_box.start(&aws);
        let offline = |event: &Event| matches!(event, Event::Offline(_));
        a_box.until(&aws, "home", offline).await;
        aws.until("it is asked again", |state| state.asked(what).len() > 2)
            .await;

        aws.recover();

        a_box
            .until(&aws, "home", |event| *event == Event::Online)
            .await;
        aws.until("the node is online", is_online(&node)).await;
        a_box.stop().await;
        aws.assert_as_recorded();
    }
}

#[tokio::test]
async fn one_tunnel_that_fails_stops_no_other() {
    let aws = Aws::replay(&["register", "online"]).await;
    let elsewhere = Aws::replay(&["register"]).await;
    let mut a_box = Box::new();
    // Nodes that AWS does not know here, as ones that their owner removed.
    a_box.register(&elsewhere, "b-unknown").await;
    a_box.register(&elsewhere, "d-unknown").await;
    let registration = |name: &str| {
        let folder = a_box
            .home
            .path()
            .join("tunnels")
            .join(format!("id-of-{name}"));
        folder.join("registration.json")
    };
    let kept = fs::read_to_string(registration("b-unknown")).unwrap();
    for (name, text) in [
        ("a-corrupt", "{".to_owned()),
        (
            "c-keyless",
            kept.replace("\"private_key\":\"", "\"private_key\":\"!"),
        ),
    ] {
        fs::create_dir(registration(name).parent().unwrap()).unwrap();
        fs::write(registration(name), text).unwrap();
    }
    fs::write(a_box.home.path().join("tunnels/.DS_Store"), "").unwrap();
    fs::create_dir(a_box.home.path().join("tunnels/empty")).unwrap();

    // The stand-in numbers its nodes, so that this one is no other's.
    for other in ["f-good", "g-good"] {
        a_box.register(&aws, other).await;
    }
    let node = a_box.register(&aws, "e-good").await;
    a_box.start(&aws);

    a_box
        .until(&aws, "e-good", |event| *event == Event::Online)
        .await;
    for other in ["f-good", "g-good"] {
        a_box
            .until(&aws, other, |event| *event == Event::Online)
            .await;
    }
    let refused = |event: &Event| matches!(event, Event::Offline(Error::Refused { .. }));
    a_box.until(&aws, "d-unknown", refused).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(a_box.events("e-good"), [Event::Online]);
    aws.until("the node is online", is_online(&node)).await;
    // What cannot be read is told of once, and by what it is kept as.
    for name in ["id-of-a-corrupt", "id-of-c-keyless"] {
        let events = a_box.events(name);
        assert!(
            matches!(&events[..], [Event::Unreadable(_)]),
            "{name}: {events:?}"
        );
        let said = format!("{events:?}");
        assert!(!said.contains("MII"), "{said}");
    }
    a_box.stop().await;
}

#[tokio::test]
async fn credentials_are_renewed_at_half_of_their_time() {
    let aws = Aws::replay(&["register", "online"]).await;
    let mut a_box = Box::new();
    a_box.register(&aws, "home").await;
    aws.credentials_hold(8);
    a_box.start(&aws);
    a_box
        .until(&aws, "home", |event| *event == Event::Online)
        .await;
    assert_eq!(
        aws.state().asked("RequestManagedInstanceRoleToken").len(),
        1
    );

    aws.until("they are renewed", |state| {
        state.asked("RequestManagedInstanceRoleToken").len() == 2
    })
    .await;
    // While the new ones fail, the old ones do.
    aws.refuse("RequestManagedInstanceRoleToken", 500, json!({}));
    let renewed = |state: &Inner| state.asked("RequestManagedInstanceRoleToken").len();
    aws.until("they are asked for again", |state| renewed(state) > 3)
        .await;
    aws.recover();

    assert_eq!(a_box.events("home"), [Event::Online]);
    a_box.stop().await;
    aws.assert_as_recorded();
}

#[tokio::test]
async fn credentials_that_are_refused_are_not_used_again() {
    let aws = Aws::replay(&["register", "online"]).await;
    let mut a_box = Box::new();
    a_box.register(&aws, "home").await;
    a_box.start(&aws);
    a_box
        .until(&aws, "home", |event| *event == Event::Online)
        .await;

    let expired = json!({"__type": "ExpiredTokenException", "message": "expired"});
    aws.refuse("UpdateInstanceInformation", 400, expired);

    aws.until("others are asked for", |state| {
        state.asked("RequestManagedInstanceRoleToken").len() > 1
    })
    .await;
    aws.recover();
    aws.until("it is online again", |_| {
        a_box.events("home").last() == Some(&Event::Online)
    })
    .await;
    a_box.stop().await;
}

#[test]
fn one_process_runs_the_tunnels() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("of-its-own").join("agent.lock");

    let first = Lock::take(&file).unwrap();
    assert!(first.is_some());
    assert!(Lock::take(&file).unwrap().is_none());

    drop(first);
    assert!(Lock::take(&file).unwrap().is_some());
}

#[tokio::test]
async fn no_secret_is_in_what_is_told_or_recorded() {
    let aws = Aws::replay(&["register", "session"]).await;
    let mut a_box = Box::new();
    let file = a_box.home.path().join("recording.jsonl");
    let service = aws.service().recorded(Recorder::create(&file).unwrap());
    let code = code("id-of-home", "home");
    let registration = register(&code, &a_box.tunnels, &service).await.unwrap();
    a_box.start_on(service, settings());
    let closed = Event::SessionClosed("Standard_Stream".into());
    a_box.until(&aws, "home", |event| *event == closed).await;
    a_box.stop().await;

    let recording = fs::read_to_string(&file).unwrap();
    let told = format!("{:?}", a_box.events("home"));
    let mut secrets = aws.state().secrets.clone();
    secrets.extend([
        registration.private_key,
        registration.fingerprint,
        registration.instance_id,
        "someone@example.com".into(),
        gethostname::gethostname().to_string_lossy().into_owned(),
        aws.url.trim_start_matches("http://127").into(),
    ]);
    assert!(secrets.len() > 15, "{secrets:?}");
    for secret in secrets {
        assert!(!recording.contains(&secret), "{secret} is in {recording}");
        assert!(!told.contains(&secret), "{secret} is in {told}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    // It is in no other's place.
    assert!(Recorder::create(&file).is_err());

    // What was recorded is what can be replayed: it holds all that the recordings here
    // do.
    let lines = |text: &str| -> Vec<serde_json::Value> {
        let lines = text.lines().map(|line| {
            let mut line: serde_json::Value = serde_json::from_str(line).unwrap();
            for name in ["exchange", "host"] {
                line.as_object_mut().unwrap().remove(name);
            }
            line
        });
        lines.collect()
    };
    let recorded = lines(&recording);
    for name in ["register", "session"] {
        let text = fs::read_to_string(format!("tests/recordings/{name}.jsonl")).unwrap();
        for line in lines(&text) {
            assert!(recorded.contains(&line), "{line} is not in {recording}");
        }
    }
}

#[tokio::test]
async fn a_refusal_is_recorded_without_what_it_names() {
    let aws = Aws::replay(&["register", "online"]).await;
    let mut a_box = Box::new();
    let file = a_box.home.path().join("recording.jsonl");
    let service = aws.service().recorded(Recorder::create(&file).unwrap());
    a_box.register(&aws, "home").await;
    let named = [
        "arn:aws:sts::123456789012:assumed-role/Box/mi-0fedcba9876543210",
        "mi-0fedcba9876543210",
        "203.0.113.7",
        "box.example.com",
        "6d9a5a56-2ab0-4d3d-93b7-0f8f1fa5c2b1",
    ];
    let [arn, node, address, host, request] = named;
    aws.refuse(
        "GET control-channel",
        403,
        json!(format!(
            "<AccessDenied><Message>User: {arn} is not authorized to open {node} at \
             {address} ({host}).</Message><RequestId>{request}</RequestId></AccessDenied>"
        )),
    );
    aws.refuse(
        "UpdateInstanceInformation",
        400,
        json!({
            "__type": "com.amazonaws.ssm#InvalidInstanceId",
            "message": format!("{node} at {host}, {address}, is no node"),
            "Account": 123456789012u64,
            "Later": {"Field": [request]},
        }),
    );
    a_box.start_on(service, settings());
    aws.until("both are refused", |state| {
        ["GET control-channel", "UpdateInstanceInformation"]
            .iter()
            .all(|what| state.asked(what).len() > 1)
    })
    .await;
    a_box.stop().await;

    let recording = fs::read_to_string(&file).unwrap();
    for named in named.iter().chain(&["123456789012", "example"]) {
        assert!(!recording.contains(named), "{named} is in {recording}");
    }
    for kept in [
        "is not authorized to open <..> at <..> <..>",
        "com.amazonaws.ssm#InvalidInstanceId",
        "<..> at <..> <..> is no node",
        r#""Later":{"Field":["<Field>"]}"#,
    ] {
        assert!(recording.contains(kept), "{kept} is not in {recording}");
    }
}
