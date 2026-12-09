//! The agent, against recorded exchanges.

mod devices;
mod replay;

use std::{fs, time::Duration};

use tokio::time::timeout;

use devices::{Device, impatient, settings};
use replay::{Aws, Inner, carrying, code};
use serde_json::json;
use zae_tunnel_agent::{
    Error, Event, Lock,
    recording::{self, Recorder},
    register,
};
use zae_tunnel_core::session::Frame;

fn is_online(node: &str) -> impl Fn(&Inner) -> bool {
    move |state| state.online.contains(node)
}

#[tokio::test]
async fn a_node_is_online_while_the_agent_runs_and_offline_after_it_stops() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    let node = a_device.register(&aws, "home").await;

    a_device.start(&aws);
    a_device
        .until(&aws, "home", |event| *event == Event::Online)
        .await;
    aws.until("the node is online", is_online(&node)).await;
    a_device.stop().await;

    aws.until("the channel closes", |state| state.online.is_empty())
        .await;
    aws.assert_as_recorded();
    assert_eq!(aws.state().goodbyes, 1);
    assert_eq!(a_device.events("home"), [Event::Online]);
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
    let pinned = fs::read_to_string("../zae-tunnel-core/upstream/aws-agent/version.txt").unwrap();
    assert_eq!(beat["AgentName"], "zae-tunnel-agent");
    assert_eq!(beat["AgentVersion"], pinned.trim());
}

#[tokio::test]
async fn one_process_runs_every_tunnel_and_takes_up_one_that_is_registered_meanwhile() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    let first = a_device.register(&aws, "first").await;
    a_device.start(&aws);
    a_device
        .until(&aws, "first", |event| *event == Event::Online)
        .await;

    let second = a_device.register(&aws, "second").await;
    a_device
        .until(&aws, "second", |event| *event == Event::Online)
        .await;

    aws.until("both are online", |state| {
        [&first, &second]
            .iter()
            .all(|node| state.online.contains(*node))
    })
    .await;
    assert_eq!(a_device.events("first"), [Event::Online]);
    a_device.stop().await;
    aws.until("both close", |state| state.goodbyes == 2).await;
    aws.assert_as_recorded();
}

#[tokio::test]
async fn a_tunnel_whose_registration_is_removed_goes_offline() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    let first = a_device.register(&aws, "first").await;
    a_device.register(&aws, "second").await;
    a_device.start(&aws);
    aws.until("both are online", |state| state.online.len() == 2)
        .await;

    fs::remove_dir_all(a_device.home.path().join("tunnels/id-of-second")).unwrap();

    aws.until("the second closes", |state| state.goodbyes == 1)
        .await;
    assert_eq!(aws.state().online, [first].into());
    assert_eq!(a_device.events("second").last(), Some(&Event::Removed));
    a_device.stop().await;
}

#[tokio::test]
async fn a_session_is_closed() {
    let aws = Aws::replay(&["register", "session", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;

    a_device.start(&aws);

    let closed = Event::SessionClosed("Standard_Stream".into());
    a_device.until(&aws, "home", |event| *event == closed).await;
    aws.until("it is said", |state| {
        state.sessions.values().any(|said| said.len() == 3)
    })
    .await;
    a_device.stop().await;
    aws.assert_as_recorded();
    let sessions = aws.state().sessions.clone();
    assert_eq!(sessions.len(), 1);
    for said in sessions.values() {
        assert_eq!(*said, ["open", "Connected", "Terminating"]);
    }
}

#[tokio::test]
async fn every_kind_of_session_but_a_ports_is_closed_once_each_and_answered_each_time() {
    let aws = Aws::replay(&["register", "session", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    // A plain session is a port's only, too.
    a_device.add("home", "echo", "9000");
    a_device.plain_access("home", "echo");
    a_device.start(&aws);
    a_device
        .until(&aws, "home", |event| *event == Event::Online)
        .await;

    // Some are said again, as when the first went unnoticed.
    for id in ["a@example.com-1", "a@example.com-2", "a@example.com-1"] {
        aws.start_session(id, "Standard_Stream");
    }
    for id in 3..=5 {
        // Nothing but the one name is a port's.
        let kinds = ["InteractiveCommands", "port", "NonInteractiveCommands"];
        aws.start_session(&format!("a@example.com-{id}"), kinds[id - 3]);
    }

    for id in 1..=5 {
        let id = format!("a@example.com-{id}");
        aws.until(&id, |state| {
            state.sessions.get(&id).is_some_and(|said| said.len() == 3)
        })
        .await;
    }
    // The recording's own is one more.
    let shells = |event: &&Event| **event == Event::SessionClosed("Standard_Stream".into());
    aws.until("each is told of", |_| {
        a_device.events("home").iter().filter(shells).count() == 3
    })
    .await;
    aws.until("each start is answered", |state| state.failed == 7)
        .await;
    a_device.stop().await;
    let opened = aws.state().asked("GET data-channel").len();
    assert_eq!(opened, 6);
}

#[tokio::test]
async fn a_session_that_plain_access_may_let_in_ends_where_its_client_never_opens_it() {
    let aws = Aws::replay(&["register", "session", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.add("home", "echo", "9000");
    a_device.plain_access("home", "echo");
    let mut settings = settings();
    settings.tunnel.session.handshake_timeout = Duration::from_millis(500);
    a_device.start_on(aws.remote(), settings);
    a_device
        .until(&aws, "home", |event| *event == Event::Online)
        .await;

    aws.start_session("a@example.com-1", "Port");

    let refused = Event::SessionRefused("the handshake took too long".into());
    let told = a_device.until(&aws, "home", |event| *event == refused);
    // In about the time that is set, and not the default.
    timeout(Duration::from_secs(8), told).await.unwrap();
    let ended = |said: &Vec<String>| said.last().is_some_and(|last| last == "Terminating");
    aws.until("it ends", |state| {
        state.sessions.get("a@example.com-1").is_some_and(ended)
    })
    .await;
    a_device.stop().await;
}

#[tokio::test]
async fn a_ports_session_too_many_is_closed_once_and_answered_each_time() {
    let aws = Aws::replay(&["register", "session", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.start(&aws);
    a_device
        .until(&aws, "home", |event| *event == Event::Online)
        .await;

    // As many as there are at once, and one more, which is said again as when the
    // answer went unnoticed.
    for id in 0..256 {
        aws.start_session(&format!("a@example.com-{id}"), "Port");
    }
    for _ in 0..2 {
        aws.start_session("a@example.com-one-more", "Port");
    }

    let closed = Event::SessionClosed("Port".into());
    a_device.until(&aws, "home", |event| *event == closed).await;
    // The recording's own is one more.
    aws.until("each start is answered", |state| state.failed == 3)
        .await;
    let told = a_device.events("home");
    assert_eq!(told.iter().filter(|event| **event == closed).count(), 1);
    a_device.stop().await;
}

#[tokio::test]
async fn a_ports_session_is_served_and_ended_where_no_client_comes() {
    let aws = Aws::replay(&["register", "session", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    let mut settings = settings();
    settings.tunnel.session.handshake_timeout = Duration::from_millis(500);
    a_device.start_on(aws.remote(), settings);
    a_device
        .until(&aws, "home", |event| *event == Event::Online)
        .await;

    // It is said again, as when the first went unnoticed.
    for _ in 0..2 {
        aws.start_session("a@example.com-1", "Port");
    }

    let refused = Event::SessionRefused("the handshake took too long".into());
    a_device
        .until(&aws, "home", |event| *event == refused)
        .await;
    let ended = |said: &Vec<String>| said.last().is_some_and(|last| last == "Terminating");
    aws.until("it ends", |state| {
        state.sessions.get("a@example.com-1").is_some_and(ended)
    })
    .await;
    let told = a_device.events("home");
    assert_eq!(told.iter().filter(|event| **event == refused).count(), 1);
    a_device.stop().await;
    let state = aws.state();
    let opened = state.asked("GET data-channel");
    // The recording's own is one more.
    assert_eq!(opened.len(), 2);
    assert_eq!(state.failed, 1);
    // It is asked what it wants, which no session that is turned away is.
    let said = &state.sessions["a@example.com-1"];
    let asked = ["open", "Connected", "open"];
    assert_eq!(said[..3], asked);
    assert!(
        said[3..said.len() - 1].iter().all(|it| it == "open"),
        "{said:?}"
    );
}

/// A device whose agent serves a session that no client has come to yet, with as long as a
/// client has to come.
async fn serving(aws: &Aws, settings: zae_tunnel_agent::Settings) -> Device {
    let mut a_device = Device::new();
    a_device.register(aws, "home").await;
    a_device.start_on(aws.remote(), settings);
    a_device
        .until(aws, "home", |event| *event == Event::Online)
        .await;
    aws.start_session("a@example.com-1", "Port");
    let opened = |state: &Inner| state.asked("GET data-channel").len() == 2;
    aws.until("its channel is open", opened).await;
    a_device
}

fn refused(event: &Event) -> bool {
    matches!(event, Event::SessionRefused(_))
}

#[tokio::test]
async fn a_session_that_aws_says_is_closed_ends_at_once() {
    let aws = Aws::replay(&["register", "session", "report"]).await;
    let mut a_device = serving(&aws, settings()).await;
    let began = std::time::Instant::now();

    let closed = json!({"MessageType": "channel_closed", "SessionId": "a@example.com-1"});
    aws.say("channel_closed", closed);

    a_device.until(&aws, "home", refused).await;
    assert!(began.elapsed() < Duration::from_secs(5));
    // It is over, so the agent says nothing more of it.
    let said = aws.state().sessions["a@example.com-1"].clone();
    assert!(!said.iter().any(|it| it == "Terminating"), "{said:?}");
    a_device.stop().await;
}

#[tokio::test]
async fn a_session_whose_channel_aws_refuses_for_long_enough_has_ended() {
    let aws = Aws::replay(&["register", "session", "report"]).await;
    let settings = zae_tunnel_agent::Settings {
        gone: Duration::from_millis(300),
        ..settings()
    };
    let mut a_device = serving(&aws, settings).await;
    let began = std::time::Instant::now();

    let refusal = json!({"__type": "ValidationException", "message": "no such session"});
    aws.refuse("POST data-channel", 400, refusal);
    aws.drop_channels();

    a_device.until(&aws, "home", refused).await;
    assert!(began.elapsed() < Duration::from_secs(8));
    assert!(aws.state().asked("POST data-channel").len() >= 3);
    a_device.stop().await;
}

#[tokio::test]
async fn a_session_whose_client_is_not_heard_from_for_long_enough_is_ended_and_aws_told() {
    let aws = Aws::replay(&["register", "session", "report"]).await;
    let mut settings = settings();
    settings.tunnel.away = Duration::from_millis(300);
    let mut a_device = serving(&aws, settings).await;
    let began = std::time::Instant::now();

    let why = Event::SessionRefused("its client was not heard from for too long".into());
    a_device.until(&aws, "home", |event| *event == why).await;
    // Well before its handshake would have taken too long.
    assert!(began.elapsed() < Duration::from_secs(5));
    let ended = |said: &Vec<String>| said.last().is_some_and(|last| last == "Terminating");
    aws.until("AWS is told", |state| {
        state.sessions.get("a@example.com-1").is_some_and(ended)
    })
    .await;
    a_device.stop().await;
}

#[tokio::test]
async fn a_session_whose_channel_cannot_be_reached_is_asked_for_again_and_again() {
    let aws = Aws::replay(&["register", "session", "report"]).await;
    let settings = zae_tunnel_agent::Settings {
        gone: Duration::from_millis(300),
        ..settings()
    };
    let mut a_device = serving(&aws, settings).await;

    aws.refuse("POST data-channel", 503, json!({}));
    aws.drop_channels();

    // For longer than a channel that is refused.
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(aws.state().asked("POST data-channel").len() >= 4);
    assert!(!a_device.events("home").iter().any(refused));
    a_device.stop().await;
}

#[tokio::test]
async fn a_session_is_taken_up_after_a_call_that_fails_and_one_that_cannot_be_is_told_of() {
    let aws = Aws::replay(&["register", "session", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    aws.refuse("POST data-channel", 500, json!({}));
    a_device.start(&aws);
    aws.until("it is tried", |state| {
        !state.asked("POST data-channel").is_empty()
    })
    .await;
    aws.recover();
    let closed = Event::SessionClosed("Standard_Stream".into());
    a_device.until(&aws, "home", |event| *event == closed).await;

    aws.refuse("POST data-channel", 400, json!({"message": "no"}));
    aws.start_session("a@example.com-1", "Standard_Stream");
    aws.start_session("a@example.com-2", "Port");
    let refused = Error::Refused {
        kind: "400".into(),
        message: "no".into(),
    };
    for event in [
        Event::SessionNotClosed(refused.clone()),
        Event::SessionNotOpened(refused),
    ] {
        a_device.until(&aws, "home", |told| *told == event).await;
    }
    // The tunnel is none the worse for it.
    aws.until("it is online", |state| state.online.len() == 1)
        .await;

    // Nor are the sessions, whose starts are said again.
    aws.recover();
    aws.start_session("a@example.com-1", "Standard_Stream");
    aws.start_session("a@example.com-2", "Port");
    for id in ["a@example.com-1", "a@example.com-2"] {
        aws.until(id, |state| state.sessions.contains_key(id)).await;
    }
    a_device.stop().await;
}

#[tokio::test]
async fn what_the_agent_does_not_act_on_is_told_of_and_not_answered() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.start(&aws);
    a_device
        .until(&aws, "home", |event| *event == Event::Online)
        .await;

    aws.say("agent_job", json!({"content": "{}"}));
    aws.say("interactive_shell", json!({"content": "not JSON"}));

    let ignored = |kind: &str| Event::Ignored(kind.into());
    for event in [ignored("agent_job"), ignored("an unreadable message")] {
        a_device.until(&aws, "home", |it| *it == event).await;
    }
    aws.until("many heartbeats", |state| {
        state.asked("UpdateInstanceInformation").len() > 4
    })
    .await;
    a_device.stop().await;
    // An answer would be no frame that was recorded.
    aws.assert_as_recorded();
}

#[tokio::test]
async fn a_lost_control_channel_comes_back() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    let node = a_device.register(&aws, "home").await;
    a_device.start_on(aws.remote(), impatient());
    a_device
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
        a_device.events("home").last() == Some(&Event::Online)
    })
    .await;
    let silent = Error::Unreachable("the control channel is silent".into());
    assert!(a_device.events("home").contains(&Event::Offline(silent)));
    a_device.stop().await;
    aws.assert_as_recorded();
}

#[tokio::test]
async fn a_channel_that_is_there_stays_open_though_nothing_is_said() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.start_on(aws.remote(), impatient());
    a_device
        .until(&aws, "home", |event| *event == Event::Online)
        .await;

    tokio::time::sleep(Duration::from_secs(3)).await;

    assert_eq!(aws.state().asked("GET control-channel").len(), 1);
    assert_eq!(a_device.events("home"), [Event::Online]);
    a_device.stop().await;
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
        let aws = Aws::replay(&["register", "online", "report"]).await;
        let mut a_device = Device::new();
        let node = a_device.register(&aws, "home").await;
        aws.refuse(what, status, body);
        a_device.start(&aws);
        let offline = |event: &Event| matches!(event, Event::Offline(_));
        a_device.until(&aws, "home", offline).await;
        aws.until("it is asked again", |state| state.asked(what).len() > 2)
            .await;

        aws.recover();

        a_device
            .until(&aws, "home", |event| *event == Event::Online)
            .await;
        aws.until("the node is online", is_online(&node)).await;
        a_device.stop().await;
        aws.assert_as_recorded();
    }
}

#[tokio::test]
async fn one_tunnel_that_fails_stops_no_other() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let elsewhere = Aws::replay(&["register"]).await;
    let mut a_device = Device::new();
    // Nodes that AWS does not know here, as ones that their owner removed.
    a_device.register(&elsewhere, "b-unknown").await;
    a_device.register(&elsewhere, "d-unknown").await;
    let registration = |name: &str| {
        let folder = a_device
            .home
            .path()
            .join("tunnels")
            .join(format!("id-of-{name}"));
        folder.join("registration.json")
    };
    let kept = fs::read_to_string(registration("b-unknown")).unwrap();
    // As it was before a tunnel had an encryption key.
    let mut older: serde_json::Value = serde_json::from_str(&kept).unwrap();
    let removed = older.as_object_mut().unwrap().remove("encryption_key");
    assert!(removed.is_some());
    for (name, text) in [
        ("a-corrupt", "{".to_owned()),
        ("a-older", older.to_string()),
        (
            "a-other-key",
            kept.replace("\"encryption_key\":\"", "\"encryption_key\":\"!"),
        ),
        (
            "a-other-broker",
            kept.replace("https://broker.example", "http://broker.example"),
        ),
        (
            "c-keyless",
            kept.replace("\"private_key\":\"", "\"private_key\":\"!"),
        ),
    ] {
        fs::create_dir(registration(name).parent().unwrap()).unwrap();
        fs::write(registration(name), text).unwrap();
    }
    fs::write(a_device.home.path().join("tunnels/.DS_Store"), "").unwrap();
    fs::create_dir(a_device.home.path().join("tunnels/empty")).unwrap();

    // The stand-in numbers its nodes, so that this one is no other's.
    for other in ["f-good", "g-good"] {
        a_device.register(&aws, other).await;
    }
    let node = a_device.register(&aws, "e-good").await;
    a_device.start(&aws);

    a_device
        .until(&aws, "e-good", |event| *event == Event::Online)
        .await;
    for other in ["f-good", "g-good"] {
        a_device
            .until(&aws, other, |event| *event == Event::Online)
            .await;
    }
    let refused = |event: &Event| matches!(event, Event::Offline(Error::Refused { .. }));
    a_device.until(&aws, "d-unknown", refused).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(a_device.events("e-good"), [Event::Online]);
    aws.until("the node is online", is_online(&node)).await;
    // What cannot be read is told of once, and by what it is kept as.
    for name in [
        "id-of-a-corrupt",
        "id-of-a-older",
        "id-of-a-other-key",
        "id-of-a-other-broker",
        "id-of-c-keyless",
    ] {
        let events = a_device.events(name);
        assert!(
            matches!(&events[..], [Event::Unreadable(_)]),
            "{name}: {events:?}"
        );
        let said = format!("{events:?}");
        assert!(!said.contains("MII"), "{said}");
    }
    let [Event::Unreadable(why)] = &a_device.events("id-of-a-older")[..] else {
        unreachable!();
    };
    assert!(why.contains("register the tunnel again"), "{why}");
    a_device.stop().await;
}

#[tokio::test]
async fn credentials_are_renewed_at_half_of_their_time() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    aws.credentials_hold(8);
    a_device.start(&aws);
    a_device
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

    assert_eq!(a_device.events("home"), [Event::Online]);
    a_device.stop().await;
    aws.assert_as_recorded();
}

#[tokio::test]
async fn credentials_that_are_refused_are_not_used_again() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.start(&aws);
    a_device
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
        a_device.events("home").last() == Some(&Event::Online)
    })
    .await;
    a_device.stop().await;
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
    let aws = Aws::replay(&["register", "session", "report"]).await;
    let mut a_device = Device::new();
    let file = a_device.home.path().join("recording.jsonl");
    let remote = aws.remote().recorded(Recorder::create(&file).unwrap());
    let code = code("id-of-home", "home");
    let registration = register(&code, &a_device.tunnels, &remote).await.unwrap();
    // As the recorded report has it.
    a_device.add("home", "the-service", "nas.home.arpa:8080");
    a_device.start_on(remote, settings());
    let closed = Event::SessionClosed("Standard_Stream".into());
    a_device.until(&aws, "home", |event| *event == closed).await;
    aws.until("it reports", |state| !state.asked("POST report").is_empty())
        .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    a_device.stop().await;

    let recording = fs::read_to_string(&file).unwrap();
    let told = format!("{:?}", a_device.events("home"));
    let mut secrets = aws.state().secrets.clone();
    secrets.extend([
        registration.private_key,
        registration.encryption_key,
        registration.tunnel.as_str().into(),
        registration.fingerprint,
        registration.instance_id,
        "someone@example.com".into(),
        gethostname::gethostname().to_string_lossy().into_owned(),
        "127.0.0.1".into(),
        "the-service".into(),
        "nas.home.arpa".into(),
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
    for name in ["register", "session", "report"] {
        let text = fs::read_to_string(format!("tests/recordings/{name}.jsonl")).unwrap();
        for line in lines(&text) {
            assert!(recorded.contains(&line), "{line} is not in {recording}");
        }
    }
}

#[tokio::test]
async fn a_refusal_is_recorded_without_what_it_names() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    let file = a_device.home.path().join("recording.jsonl");
    let remote = aws.remote().recorded(Recorder::create(&file).unwrap());
    a_device.register(&aws, "home").await;
    let named = [
        "arn:aws:sts::123456789012:assumed-role/Device/mi-0fedcba9876543210",
        "mi-0fedcba9876543210",
        "203.0.113.7",
        "device.example.com",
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
    a_device.start_on(remote, settings());
    aws.until("both are refused", |state| {
        ["GET control-channel", "UpdateInstanceInformation"]
            .iter()
            .all(|what| state.asked(what).len() > 1)
    })
    .await;
    a_device.stop().await;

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

#[test]
fn a_recording_names_no_host_but_awss() {
    for (host, kept) in [
        ("ssm.us-east-1.amazonaws.com", "ssm.us-east-1.amazonaws.com"),
        (
            "ssmmessages.us-east-1.amazonaws.com",
            "ssmmessages.us-east-1.amazonaws.com",
        ),
        // A broker's, with the id of its API in it, or a person's domain.
        ("a1b2c3d4e5.execute-api.us-east-1.amazonaws.com", "<host>"),
        ("tunnel.example.com", "<host>"),
        ("ssm.example.com", "<host>"),
        ("ssm.a.b.amazonaws.com", "<host>"),
        ("a.ssm.us-east-1.amazonaws.com", "<host>"),
        ("127.0.0.1", "<host>"),
    ] {
        assert_eq!(recording::host(host), kept);
    }
}

#[test]
fn a_recording_has_nothing_of_what_a_sessions_streams_carry() {
    let written = [
        "<b>a page</b>".as_bytes(),
        br#"{"error":"of an app"}"#,
        "\u{fffd}plain".as_bytes(),
    ];
    for written in written {
        // As AWS's own ends carry it, with nothing of ours above it.
        let message = carrying("input_stream_data", 0, 1, written);
        let kept = recording::frame(&Frame::Binary(message.into())).to_string();
        assert!(
            kept.contains(&format!("<{} bytes>", written.len())),
            "{kept}"
        );
        for part in ["page", "app", "plain", "<b>"] {
            assert!(!kept.contains(part), "{kept}");
        }
    }
}
