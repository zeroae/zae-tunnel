//! The client's driver and the agent's, joined directly. The client calls a broker that
//! stands in for a deployment's, and the WebSocket that it opens is the agent's own:
//! there is no AWS, and nothing that acts as its session service.

mod asked;
mod encryption;
mod ends;
// The issuer that ships, on AWS's emulator, which runs on Linux alone.
#[cfg(target_os = "linux")]
mod issuer;
#[cfg(target_os = "linux")]
mod issuer_world;
mod plain;
mod recovery;
mod released;

// AWS's services and a broker's addresses, replayed, for the agent of a release before.
#[path = "../../../zae-tunnel-agent/tests/replay/mod.rs"]
mod replay;

use std::{
    collections::{HashMap, HashSet},
    io,
    num::NonZeroU64,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use ends::{Ends, payload, settings, token};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::{Instant, sleep, timeout},
};
use zae_tunnel_agent::{Configuration, Event, Settings};
use zae_tunnel_client::{AccessToken, Client, Error, ListenOptions, Listener, Refusal};
use zae_tunnel_core::{grant::Protocol, session::Received, tunnel};
use zae_tunnel_native::driver::{Happened, StreamError};
use zae_tunnel_rust_example::{Cut, Listening, Shown, Transferred, cut, hold, show, transfer};

#[tokio::test]
async fn a_program_reaches_an_app_on_a_device() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;

    let mut stream = ends.client.connect("home", "echo").await.unwrap();
    stream.write_all(b"hello").await.unwrap();
    let mut answer = [0; 5];
    stream.read_exact(&mut answer).await.unwrap();

    assert_eq!(&answer, b"hello");
    // The other end of each way is its own.
    stream.shutdown().await.unwrap();
    let mut rest = Vec::new();
    stream.read_to_end(&mut rest).await.unwrap();
    assert_eq!(rest, b"");
}

#[tokio::test]
async fn what_crosses_the_clients_socket_is_encrypted() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let sent = payload(100_000);

    let stream = ends.client.connect("home", "echo").await.unwrap();
    let (mut receiver, mut sender) = tokio::io::split(stream);
    let mut answer = vec![0; sent.len()];
    let (written, read) = tokio::join!(sender.write_all(&sent), receiver.read_exact(&mut answer));
    written.unwrap();
    read.unwrap();
    assert!(answer == sent);

    let crossed = ends.crossed();
    // What is in the clear there is found, and each way has carried all.
    assert!(crossed.has(b"the-token-of-session-1"));
    assert!(crossed.bytes() > 2 * sent.len());
    for part in sent.chunks(16).step_by(100) {
        assert!(!crossed.has(part));
    }
}

#[tokio::test]
async fn the_example_shows_what_crossed() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let token = || async { Ok(AccessToken::new("the-access-token")) };

    let shown = show(ends.client.broker(), token, "home", "echo").await;

    let shown = shown.unwrap();
    assert!(shown.echoed > 50_000);
    assert!(shown.crossed > 2 * shown.echoed);
    let expected = Shown {
        before: 0,
        after: 1,
        token_crossed: true,
        payload_crossed: false,
        ..shown.clone()
    };
    assert_eq!(shown, expected);
    assert!(
        shown
            .to_string()
            .ends_with("token is among them: yes\nthe payload is among them: no")
    );

    let error = show(ends.client.broker(), token, "home", "another").await;
    assert_eq!(error, Err(Error::Refused(Refusal::ServiceUnknown)));
    let refusal = json!({"error": "tunnel_offline", "message": "why"});
    ends.state().refusals.insert("/sessions", (409, refusal));
    let error = show(ends.client.broker(), token, "home", "echo").await;
    assert_eq!(error, Err(Error::TunnelOffline("why".into())));
}

#[tokio::test]
async fn the_example_ends_its_session_when_the_app_sends_back_something_else() {
    let ends = Ends::start().await;
    let app = TcpListener::bind("127.0.0.1:0").await.unwrap();
    ends.add_service("upper", &app.local_addr().unwrap().to_string());
    tokio::spawn(async move {
        let (mut connection, _) = app.accept().await.unwrap();
        let mut buffer = [0; 16 * 1024];
        loop {
            let count = connection.read(&mut buffer).await.unwrap();
            if count == 0 {
                break;
            }
            buffer[..count].make_ascii_uppercase();
            connection.write_all(&buffer[..count]).await.unwrap();
        }
        connection.shutdown().await.unwrap();
    });
    let token = || async { Ok(AccessToken::new("the-access-token")) };

    let error = show(ends.client.broker(), token, "home", "upper").await;

    let sent = Error::SessionLost("the app sent something else".into());
    assert_eq!(error, Err(sent));
    // Once, at `/terminate` or at `/resume`, as the cut transfer's below.
    assert_eq!(ends.state().ended, ["session-1"]);
}

#[tokio::test]
async fn the_example_shows_a_transfer_that_a_cut_leaves_intact() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let token = || async { Ok(AccessToken::new("the-access-token")) };
    let seconds = Duration::from_secs(3);

    let shown = cut(
        ends.client.broker(),
        token,
        "home",
        "echo",
        seconds,
        4 << 20,
    )
    .await;

    let shown = shown.unwrap();
    assert!(shown.resumes >= 1, "{shown:?}");
    let expected = Cut {
        cut: seconds,
        sessions: 1,
        sent: 4 << 20,
        intact: true,
        stayed_open: true,
        ..shown
    };
    assert_eq!(shown, expected);
    assert!(
        shown
            .to_string()
            .ends_with("the connection stayed open: yes")
    );
    // The example ended its session as it was done, once: at `/terminate`, or at `/resume`
    // when its connection was lost before it heard that the agent ended the session it
    // closed. The broker ends one that is over then, and the client asks for no more
    // (`resume` in `crates/zae-tunnel-broker/src/sessions.rs`).
    assert_eq!(ends.state().ended, ["session-1"]);
}

#[tokio::test]
async fn the_example_shows_what_listening_starts() {
    let ends = Ends::start().await;
    ends.add_app_service("http").await;
    ends.add_app_service("echo").await;
    let token = || async { Ok(AccessToken::new("the-access-token")) };
    let services = ["http".to_owned(), "echo".to_owned()];

    let listening = Listening::start(ends.client.broker(), token, "home", &services, |_| {});
    let listening = listening.await.unwrap();

    let listeners = listening.listeners();
    let names: Vec<_> = listeners.iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["http", "echo"]);
    let counted = "sessions started: 0, further grants: 0";
    assert_eq!(listening.count().to_string(), counted);
    let answer = fetch(&listeners[0].1, "/source/24").await;
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
    let counted = "sessions started: 1, further grants: 0";
    assert_eq!(listening.count().to_string(), counted);

    listening.connect().await.unwrap();

    let counted = "sessions started: 1, further grants: 1";
    assert_eq!(listening.count().to_string(), counted);
    assert_eq!(ends.state().asked.len(), 1);
    assert_eq!(ends.state().further.len(), 1);

    let misspelt = json!({"error": "no_such_service", "message": "why"});
    ends.state().refusals.insert("/check", (404, misspelt));
    let token = || async { Ok(AccessToken::new("the-access-token")) };
    let listening = Listening::start(ends.client.broker(), token, "hoem", &services, |_| {});
    let error = listening.await.err();
    assert_eq!(error, Some(Error::NoSuchService("why".into())));
}

#[tokio::test]
async fn the_example_holds_a_stream_and_shows_the_grants_that_took() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.state().grant_holds = 4;
    let token = || async { Ok(AccessToken::new("the-access-token")) };
    let time = Duration::from_secs(8);

    let held = hold(ends.client.broker(), token, "home", "echo", time).await;

    let held = held.unwrap();
    assert!((7..=9).contains(&held.echoes), "{held:?}");
    assert_eq!(held.count.sessions, 1);
    assert!((2..=6).contains(&held.count.further_grants), "{held:?}");
    let count = format!("further grants: {}", held.count.further_grants);
    assert!(held.to_string().ends_with(&count), "{held}");

    let ends = ends_with_short_grant_grace().await;
    ends.add_app_service("echo").await;
    ends.state().grant_holds = 4;
    ends.state().gives_no_more = true;
    let error = hold(ends.client.broker(), token, "home", "echo", time).await;
    assert_eq!(error, Err(Error::Refused(Refusal::GrantExpired)));
}

#[tokio::test]
async fn no_session_is_started_before_a_program_connects() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    for (tunnel, service) in [("", "echo"), ("a home", "echo"), ("home", "No Name")] {
        let error = ends.client.connect(tunnel, service).await.unwrap_err();
        assert!(matches!(error, Error::InvalidName(_)), "{error}");
    }
    assert_eq!(ends.state().asked, [] as [Value; 0]);

    let _stream = ends.client.connect("home", "echo").await.unwrap();

    let asked = ends.state().asked.clone();
    let keys: HashSet<_> = asked.iter().map(|it| it["client_key"].clone()).collect();
    let expected = json!({
        "tunnel": "home",
        "service": "echo",
        "client_key": keys.iter().next(),
        "protocols": [
            "Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256",
            "Noise_IK_25519_ChaChaPoly_SHA256",
        ],
    });
    assert_eq!(asked, [expected]);
}

#[tokio::test]
async fn streams_to_two_services_of_a_tunnel_share_one_session() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.add_app_service("sink").await;

    let mut echo = ends.client.connect("home", "echo").await.unwrap();
    let mut sink = ends.client.connect("home", "sink").await.unwrap();
    let mut another = ends.client.connect("home", "echo").await.unwrap();

    for stream in [&mut echo, &mut another] {
        stream.write_all(b"hello").await.unwrap();
        let mut answer = [0; 5];
        stream.read_exact(&mut answer).await.unwrap();
        assert_eq!(&answer, b"hello");
    }
    sink.write_all(b"3\nabc").await.unwrap();
    let report = read_to_end(sink).await.unwrap();
    assert!(report.starts_with(b"3 ba7816bf"), "{report:?}");
    // One was started, and one further grant was issued in it.
    assert_eq!(ends.state().asked.len(), 1);
    let further = json!({"session": "session-1", "service": "sink"});
    assert_eq!(ends.state().further, [further]);
}

#[tokio::test]
async fn a_session_is_kept_until_its_client_is_gone_and_shared_by_its_clones() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let client = ends.another_client();
    let clone = client.clone();
    let ended = |event: &Event| matches!(event, Event::SessionEnded(_));

    drop(client.connect("home", "echo").await.unwrap());
    drop(client);
    sleep(Duration::from_millis(500)).await;
    drop(clone.connect("home", "echo").await.unwrap());

    assert_eq!(ends.state().asked.len(), 1);
    assert!(!ends.state().events.iter().any(ended));
    drop(clone);
    ends.event("end of the session", ended).await;
}

#[tokio::test]
async fn clients_that_one_person_has_in_a_process_share_a_session() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.add_app_service("sink").await;
    let [first, second] = ["ann", "ann"].map(|person| ends.client_of(person));
    let ended = |event: &Event| matches!(event, Event::SessionEnded(_));

    first.connect("home", "echo").await.unwrap();
    let mut stream = second.connect("home", "echo").await.unwrap();

    stream.write_all(b"hello").await.unwrap();
    let mut answer = [0; 5];
    stream.read_exact(&mut answer).await.unwrap();
    assert_eq!(&answer, b"hello");
    assert_eq!(ends.state().asked.len(), 1);
    // The broker gave it to each, and to each once.
    second.connect("home", "echo").await.unwrap();
    let further = |service: &str| json!({"session": "session-1", "service": service});
    assert_eq!(ends.state().further, [further("echo")]);
    second.connect("home", "sink").await.unwrap();
    first.connect("home", "sink").await.unwrap();
    assert_eq!(ends.state().further, [further("echo"), further("sink")]);

    // It is there while either has it.
    drop((first, stream));
    sleep(Duration::from_millis(500)).await;
    second.connect("home", "echo").await.unwrap();
    assert_eq!(ends.state().asked.len(), 1);
    assert!(!ends.state().events.iter().any(ended));
    // Or a stream of it, whose client is gone.
    let mut stream = second.connect("home", "echo").await.unwrap();
    drop(second);
    ends.client_of("ann").connect("home", "echo").await.unwrap();
    assert_eq!(ends.state().asked.len(), 1);
    stream.write_all(b"hello").await.unwrap();
    stream.read_exact(&mut answer).await.unwrap();
    drop(stream);
    ends.event("end of the session", ended).await;
    ends.client_of("ann").connect("home", "echo").await.unwrap();
    assert_eq!(ends.state().asked.len(), 2);
}

#[tokio::test]
async fn clients_that_connect_at_the_same_time_share_a_session_and_the_next_after_it() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.add_app_service("sink").await;
    let [a, b, c] = ["ann"; 3].map(|person| ends.client_of(person));
    let connect = async || {
        let streams = tokio::join!(
            a.connect("home", "echo"),
            b.connect("home", "sink"),
            c.connect("home", "sink"),
        );
        (streams.0.unwrap(), streams.1.unwrap(), streams.2.unwrap())
    };

    let (stream, _, _) = connect().await;
    assert_eq!(ends.state().asked.len(), 1);

    ends.end_sessions();
    read_to_end(stream).await.unwrap_err();
    connect().await;
    assert_eq!(ends.state().asked.len(), 2);
}

#[tokio::test]
async fn a_client_uses_no_session_that_the_broker_does_not_give_it() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let ann = ends.client_of("ann");
    ann.connect("home", "echo").await.unwrap();

    // Those who are not known to be the same person ask for no session of another's.
    // They are all there at once.
    let strangers = [
        ends.client_of("bob"),
        ends.another_client(),
        ends.another_client(),
        ends.client_with("e30.e30.ann".into()),
        ends.client_with("e30.e30.ann".into()),
        ends.client_with("e30.%.ann".into()),
        ends.client_with(token("", "ann")),
        ends.client_with(token("", "ann")),
    ];
    for client in &strangers {
        client.connect("home", "echo").await.unwrap();
    }
    assert_eq!(ends.state().asked.len(), 9);
    assert_eq!(ends.state().further, [] as [Value; 0]);

    // Whoever says that they are one has the broker's word for it, or their own session.
    let eve = ends.client_with(token("ann", "eve"));
    eve.connect("home", "echo").await.unwrap();
    assert_eq!(ends.state().asked.len(), 10);
    let further = json!({"session": "session-1", "service": "echo"});
    let nobody = ends.client_with(token("ann", "nobody"));
    let error = nobody.connect("home", "echo").await.unwrap_err();
    assert!(matches!(error, Error::SignInNeeded(_)), "{error}");

    ann.connect("home", "echo").await.unwrap();
    assert_eq!(ends.state().asked.len(), 10);
    // What the broker was asked for by whoever it knows, and nothing for `nobody`.
    assert_eq!(ends.state().further, [further]);
}

#[tokio::test]
async fn a_session_that_the_broker_does_not_give_makes_room_for_one_that_is_shared() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let eve = ends.client_with(token("ann", "eve"));
    let mut stream = eve.connect("home", "echo").await.unwrap();

    // One after the other, and at the same time.
    let ann = ends.client_of("ann");
    ann.connect("home", "echo").await.unwrap();
    let [a, b] = ["ann", "ann"].map(|person| ends.client_of(person));
    let both = tokio::join!(a.connect("home", "echo"), b.connect("home", "echo"));

    both.0.unwrap();
    both.1.unwrap();
    assert_eq!(ends.state().asked.len(), 2);
    let further = |session: &str| json!({"session": session, "service": "echo"});
    let expected = ["session-1", "session-2", "session-2"].map(further);
    assert_eq!(ends.state().further, expected);
    // Whoever has the other goes on with it.
    stream.write_all(b"hello").await.unwrap();
    stream.read_exact(&mut [0; 5]).await.unwrap();
    eve.connect("home", "echo").await.unwrap();
    assert_eq!(ends.state().asked.len(), 2);
}

#[tokio::test]
async fn a_session_to_a_tunnel_that_had_the_name_before_is_not_joined() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let [first, second] = ["ann", "ann"].map(|person| ends.client_of(person));
    first.connect("home", "echo").await.unwrap();
    let refusal = || (404, json!({"error": "no_such_service", "message": "why"}));

    // The broker has the service, and not for the session's tunnel.
    ends.state().refusals.insert("/grants", refusal());
    second.connect("home", "echo").await.unwrap();

    assert_eq!(ends.state().asked.len(), 2);
    let checked = json!({"tunnel": "home", "service": "echo"});
    assert_eq!(ends.state().checked, [checked]);

    // It has it for neither.
    let third = ends.client_of("ann");
    for path in ["/grants", "/check"] {
        ends.state().refusals.insert(path, refusal());
    }
    let error = third.connect("home", "another").await.unwrap_err();
    assert_eq!(error, Error::NoSuchService("why".into()));
    third.connect("home", "echo").await.unwrap();
    assert_eq!(ends.state().asked.len(), 2);
}

#[tokio::test]
async fn a_client_that_waits_for_a_session_is_not_stopped_by_what_stops_another() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.add_app_service("sink").await;
    let signed_out = Arc::new(AtomicBool::new(false));
    let out = signed_out.clone();
    let first = Client::new(ends.client.broker(), move || {
        let out = out.load(Ordering::SeqCst);
        std::future::ready(match out {
            true => Err(Error::SignInNeeded("why".into())),
            false => Ok(AccessToken::new(token("ann", "ann"))),
        })
    });
    let first = first.unwrap();
    let second = ends.client_of("ann");
    first.connect("home", "echo").await.unwrap();
    second.connect("home", "echo").await.unwrap();

    signed_out.store(true, Ordering::SeqCst);
    let [a, b] = [&first, &second].map(|client| client.connect("home", "sink"));
    let (a, b) = tokio::join!(a, b);

    assert_eq!(a.unwrap_err(), Error::SignInNeeded("why".into()));
    b.unwrap();

    // Nor by its own token, which is not what it was when the wait began.
    let calls = AtomicUsize::new(0);
    let late = Client::new(ends.client.broker(), move || {
        let holds = calls.fetch_add(1, Ordering::SeqCst) > 0;
        let is = if holds { "bob" } else { "nobody" };
        std::future::ready(Ok(AccessToken::new(token("bob", is))))
    });
    let late = late.unwrap();
    let first = ends.client_of("bob");
    let [a, b] = [&first, &late].map(|client| client.connect("home", "echo"));
    let (a, b) = tokio::join!(a, b);
    a.unwrap();
    b.unwrap();
    assert_eq!(ends.state().asked.len(), 2);

    // Nor does it ask for a session of whoever it was when the wait began.
    let further = ends.state().further.clone();
    let calls = AtomicUsize::new(0);
    let turned = Client::new(ends.client.broker(), move || {
        let before = calls.fetch_add(1, Ordering::SeqCst) == 0;
        let person = if before { "bob" } else { "carol" };
        std::future::ready(Ok(AccessToken::new(token(person, person))))
    });
    turned.unwrap().connect("home", "echo").await.unwrap();
    assert_eq!(ends.state().asked.len(), 3);
    assert_eq!(ends.state().further, further);
}

#[tokio::test]
async fn a_session_is_there_for_whoever_waited_for_it_though_its_starter_is_gone() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    // Which of the two is told first is a matter of chance.
    for round in 1..=20 {
        let person = format!("ann-{round}");
        let [first, second] = [&person, &person].map(|person| ends.client_of(person));
        let starting = tokio::spawn(async move { first.connect("home", "echo").await.is_ok() });
        while ends.state().asked.len() < round {
            tokio::task::yield_now().await;
        }
        let waiting = tokio::spawn(async move { second.connect("home", "echo").await.map(drop) });
        tokio::task::yield_now().await;

        starting.abort();

        waiting.await.unwrap().unwrap();
        assert_eq!(ends.state().asked.len(), round);
    }
}

#[tokio::test]
async fn clients_of_two_brokers_share_no_session() {
    let (one, other) = (Ends::start().await, Ends::start().await);
    for ends in [&one, &other] {
        ends.add_app_service("echo").await;
    }
    let clients = [one.client_of("ann"), other.client_of("ann")];

    for client in &clients {
        client.connect("home", "echo").await.unwrap();
    }

    for ends in [&one, &other] {
        assert_eq!(ends.state().asked.len(), 1);
        assert_eq!(ends.state().further, [] as [Value; 0]);
    }
}

#[tokio::test]
async fn what_stops_one_clients_start_is_not_told_to_another() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let [first, second] = ["ann", "ann"].map(|person| ends.client_of(person));
    let refusal = json!({"error": "tunnel_offline", "message": "why"});
    ends.state().refusals.insert("/sessions", (409, refusal));

    let [a, b] = [&first, &second].map(|client| client.connect("home", "echo"));
    let (a, b) = tokio::join!(a, b);

    assert_eq!(a.unwrap_err(), Error::TunnelOffline("why".into()));
    b.unwrap();
    assert_eq!(ends.state().asked.len(), 2);

    // It has no part in the session until the broker says so.
    for path in ["/grants", "/check"] {
        let refusal = json!({"error": "no_such_service", "message": "why"});
        ends.state().refusals.insert(path, (404, refusal));
    }
    let error = first.connect("home", "echo").await.unwrap_err();
    assert_eq!(error, Error::NoSuchService("why".into()));
    first.connect("home", "echo").await.unwrap();
    assert_eq!(ends.state().asked.len(), 2);
}

#[tokio::test]
async fn a_client_waits_for_no_session_that_another_runtime_carries() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let runtime = || {
        let mut runtime = tokio::runtime::Builder::new_current_thread();
        runtime.enable_all().build().unwrap()
    };
    let [first, second] = ["ann", "ann"].map(|person| ends.client_of(person));

    let connected = tokio::task::spawn_blocking(move || {
        let (one, other) = (runtime(), runtime());
        one.block_on(first.connect("home", "echo")).unwrap();
        // Nothing of the first runtime's goes on meanwhile.
        let connect = second.connect("home", "echo");
        let patience = Duration::from_secs(10);
        let connect = other.block_on(async { timeout(patience, connect).await });
        drop((one, first));
        connect.map(|stream| stream.is_ok())
    });

    assert_eq!(connected.await.unwrap(), Ok(true));
    assert_eq!(ends.state().asked.len(), 2);
}

#[tokio::test]
async fn a_session_that_is_over_is_not_used_again() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let stream = ends.client.connect("home", "echo").await.unwrap();
    ends.end_sessions();
    read_to_end(stream).await.unwrap_err();

    let mut stream = ends.client.connect("home", "echo").await.unwrap();

    stream.write_all(b"hello").await.unwrap();
    let mut answer = [0; 5];
    stream.read_exact(&mut answer).await.unwrap();
    assert_eq!(ends.state().asked.len(), 2);
}

#[tokio::test]
async fn who_connects_at_the_same_time_shares_one_start_and_one_further_grant() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.add_app_service("sink").await;

    let connects = ["echo", "sink", "echo", "sink", "sink"]
        .map(|service| ends.client.connect("home", service));
    let [a, b, c, d, e] = connects;
    let (a, b, c, d, e) = tokio::join!(a, b, c, d, e);

    for stream in [a, b, c, d, e] {
        stream.unwrap().write_all(b"3\nabc").await.unwrap();
    }
    assert_eq!(ends.state().asked.len(), 1);
    let further = json!({"session": "session-1", "service": "sink"});
    assert_eq!(ends.state().further, [further]);

    // So is what comes of it, and only theirs: the next asks again.
    let client = ends.another_client();
    let refusal = json!({"error": "tunnel_offline", "message": "why"});
    ends.state().refusals.insert("/sessions", (409, refusal));
    let [a, b] = ["echo", "sink"].map(|service| client.connect("home", service));
    let (a, b) = tokio::join!(a, b);
    let offline = Error::TunnelOffline("why".into());
    assert_eq!(a.unwrap_err(), offline);
    assert_eq!(b.unwrap_err(), offline);
    assert_eq!(ends.state().asked.len(), 2);
    client.connect("home", "echo").await.unwrap();
    assert_eq!(ends.state().asked.len(), 3);

    // A further grant's is no matter of the session's.
    let refusal = json!({"error": "no_such_service", "message": "why"});
    ends.state().refusals.insert("/grants", (404, refusal));
    let [a, b] = ["sink", "sink"].map(|service| client.connect("home", service));
    let (a, b) = tokio::join!(a, b);
    let none = Error::NoSuchService("why".into());
    assert_eq!(a.unwrap_err(), none);
    assert_eq!(b.unwrap_err(), none);
    client.connect("home", "sink").await.unwrap();
    assert_eq!(ends.state().asked.len(), 3);
    assert_eq!(ends.state().further.len(), 3);
}

#[tokio::test]
async fn why_a_start_failed_is_told_to_those_it_is_true_for() {
    // What the broker says once, and whether it says it of the tunnel or of a service.
    for (status, error, of_the_tunnel) in [
        (409, "tunnel_offline", true),
        (409, "protocol_unsupported", true),
        (503, "unavailable", true),
        (404, "no_such_service", false),
    ] {
        let ends = Ends::start().await;
        ends.add_app_service("echo").await;
        ends.add_app_service("sink").await;
        let refusal = json!({"error": error, "message": "why"});
        ends.state().refusals.insert("/sessions", (status, refusal));

        let connects = ["echo", "sink", "echo"].map(|service| ends.client.connect("home", service));
        let [a, b, c] = connects;
        let (a, b, c) = tokio::join!(a, b, c);

        let why = a.unwrap_err();
        assert_eq!(c.unwrap_err(), why, "{error}");
        assert_eq!(b.err(), of_the_tunnel.then_some(why), "{error}");
        let starts = if of_the_tunnel { 1 } else { 2 };
        assert_eq!(ends.state().asked.len(), starts, "{error}");
    }
}

#[tokio::test]
async fn a_cap_and_aws_s_limit_on_starts_reach_the_caller_each_by_its_name() {
    let reason = "you can have 10 live sessions: end one, or ask again in 1 minute";
    let capped = json!({"error": "cap_reached", "message": reason, "retry_after": 60});
    let busy = json!({"error": "busy", "message": "why"});
    for (status, refusal, expected, name) in [
        (
            429,
            capped,
            Error::CapReached {
                reason: reason.into(),
                retry_after: Duration::from_secs(60),
            },
            "cap reached",
        ),
        (503, busy, Error::Busy("why".into()), "busy"),
    ] {
        let ends = Ends::start().await;
        ends.add_app_service("echo").await;
        ends.state().refusals.insert("/sessions", (status, refusal));

        let error = ends.client.connect("home", "echo").await.unwrap_err();

        assert_eq!(error, expected);
        assert_eq!(error.name(), name);
    }
}

#[tokio::test]
async fn a_start_goes_on_for_the_next_when_who_wanted_it_does_not_wait() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let under_way = async {
        while ends.state().asked.is_empty() {
            sleep(Duration::from_millis(1)).await;
        }
    };
    tokio::select! {
        stream = ends.client.connect("home", "echo") => panic!("{stream:?}"),
        () = under_way => {}
    }

    ends.client.connect("home", "echo").await.unwrap();

    assert_eq!(ends.state().asked.len(), 1);
}

#[tokio::test]
async fn why_there_is_no_further_grant_reaches_the_caller_by_its_name() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.add_app_service("sink").await;
    let mut echo = ends.client.connect("home", "echo").await.unwrap();
    for (status, code, expected) in [
        (404, "no_such_service", Error::NoSuchService("why".into())),
        (404, "no_such_session", Error::SessionLost("why".into())),
    ] {
        let refusal = json!({"error": code, "message": "why"});
        ends.state().refusals.insert("/grants", (status, refusal));
        let error = ends.client.connect("home", "sink").await.unwrap_err();
        assert_eq!(error, expected);
    }
    // The agent's reason.
    ends.state().grant_holds = -3600;
    let error = ends.client.connect("home", "sink").await.unwrap_err();
    assert_eq!(error, Error::Refused(Refusal::GrantExpired));
    // The session goes on.
    echo.write_all(b"hello").await.unwrap();
    let mut answer = [0; 5];
    echo.read_exact(&mut answer).await.unwrap();
    ends.state().grant_holds = 3600;
    ends.client.connect("home", "sink").await.unwrap();
    assert_eq!(ends.state().asked.len(), 1);

    // Unless its agent ends it, which it does for a grant that is not the broker's.
    ends.state().signs_with = 2;
    ends.add_app_service("http").await;
    let error = ends.client.connect("home", "http").await.unwrap_err();
    assert!(matches!(error, Error::SessionLost(_)), "{error}");
}

#[tokio::test]
async fn more_streams_than_a_session_has_is_its_own_error_and_the_session_goes_on() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let mut streams = Vec::new();
    let error = loop {
        match ends.client.connect("home", "echo").await {
            Ok(stream) => streams.push(stream),
            Err(error) => break error,
        }
    };

    assert!(streams.len() >= 200, "{}", streams.len());
    assert_eq!(error.name(), "too many streams");
    for stream in [0, streams.len() - 1] {
        let stream = &mut streams[stream];
        stream.write_all(b"hello").await.unwrap();
        let mut answer = [0; 5];
        stream.read_exact(&mut answer).await.unwrap();
    }
    assert_eq!(ends.state().asked.len(), 1);
}

#[tokio::test]
async fn a_grant_that_ran_out_is_not_used_again() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.state().grant_holds = 2;
    ends.client.connect("home", "echo").await.unwrap();
    sleep(Duration::from_secs(3)).await;
    ends.state().grant_holds = 3600;

    let mut stream = ends.client.connect("home", "echo").await.unwrap();

    stream.write_all(b"hello").await.unwrap();
    let mut answer = [0; 5];
    stream.read_exact(&mut answer).await.unwrap();
    assert_eq!(ends.state().asked.len(), 1);
}

/// Has bytes echoed for so many seconds.
async fn echoes_for(stream: &mut zae_tunnel_client::Stream, seconds: u64) {
    for _ in 0..seconds * 4 {
        stream.write_all(b"hello").await.unwrap();
        let mut answer = [0; 5];
        stream.read_exact(&mut answer).await.unwrap();
        sleep(Duration::from_millis(250)).await;
    }
}

#[tokio::test]
async fn a_stream_outlasts_its_grant_while_the_broker_gives_fresh_ones() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.add_app_service("sink").await;
    ends.state().grant_holds = 4;
    let mut stream = ends.client.connect("home", "echo").await.unwrap();
    // Nothing is renewed for one that is over.
    let mut over = ends.client.connect("home", "sink").await.unwrap();
    over.write_all(b"0\n").await.unwrap();
    read_to_end(over).await.unwrap();

    echoes_for(&mut stream, 10).await;

    assert_eq!(ends.state().asked.len(), 1);
    let further = ends.state().further.clone();
    let (sink, echo) = further.split_first().unwrap();
    assert_eq!(*sink, json!({"session": "session-1", "service": "sink"}));
    let fresh = json!({"session": "session-1", "service": "echo"});
    assert!(echo.iter().all(|it| *it == fresh), "{further:?}");
    assert!((3..=6).contains(&echo.len()), "{further:?}");
}

#[tokio::test]
async fn an_idle_client_makes_no_calls_and_has_a_fresh_grant_for_its_next_stream() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.state().grant_holds = 4;
    let mut stream = ends.client.connect("home", "echo").await.unwrap();
    stream.shutdown().await.unwrap();
    read_to_end(stream).await.unwrap();
    sleep(Duration::from_secs(6)).await;
    assert_eq!(ends.state().further, [] as [Value; 0]);

    ends.state().grant_holds = 3600;
    let mut stream = ends.client.connect("home", "echo").await.unwrap();

    echoes_for(&mut stream, 1).await;
    assert_eq!(ends.state().asked.len(), 1);
    assert_eq!(ends.state().further.len(), 1);
}

async fn ends_with_short_grant_grace() -> Ends {
    // The agent hears its quiet client as it pings it, and the client has this long from
    // then for a fresh grant once one ran out.
    let mut settings = settings();
    settings.tunnel.ping_in_use = Duration::from_millis(200);
    settings.tunnel.grace = Duration::from_millis(500);
    Ends::with(settings).await
}

#[tokio::test]
async fn a_stream_whose_grant_runs_out_is_closed_at_both_ends_and_the_reason_is_named() {
    let ends = ends_with_short_grant_grace().await;
    let app = app_of_ones_own(&ends).await;
    ends.state().grant_holds = 4;
    ends.state().gives_no_more = true;
    let began = Instant::now();
    let mut stream = ends.client.connect("home", "own").await.unwrap();
    stream.write_all(b"hello").await.unwrap();
    let mut apps = app.accept().await.unwrap().0;

    let error = read_to_end(stream).await.unwrap_err();

    let error = Error::of(&error);
    assert_eq!(error, Some(&Error::Refused(Refusal::GrantExpired)));
    assert_eq!(end_of(&mut apps).await, io::ErrorKind::ConnectionReset);
    // The date of a grant is in whole seconds.
    let lasted = began.elapsed().as_secs_f32();
    assert!((2.5..6.0).contains(&lasted), "{lasted}");
    let fresh = json!({"session": "session-1", "service": "own"});
    let further = ends.state().further.clone();
    assert!((1..=4).contains(&further.len()), "{further:?}");
    assert!(further.iter().all(|it| *it == fresh));

    // The session goes on, for whoever has a grant.
    ends.state().gives_no_more = false;
    ends.client.connect("home", "own").await.unwrap();
    assert_eq!(ends.state().asked.len(), 1);
}

#[tokio::test]
async fn a_streams_fresh_grants_are_asked_for_with_the_token_of_whoever_opened_it() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.state().grant_holds = 4;
    // The one who starts the session has a token, and then none.
    let given = Arc::new(AtomicUsize::new(0));
    let calls = given.clone();
    let once = move || {
        let first = calls.fetch_add(1, Ordering::SeqCst) == 0;
        std::future::ready(match first {
            true => Ok(AccessToken::new(token("ann", "ann"))),
            false => Err(Error::SignInNeeded("no more".into())),
        })
    };
    let first = Client::new(ends.client.broker(), once).unwrap();
    let mut its = first.connect("home", "echo").await.unwrap();
    let second = ends.client_of("ann");
    let mut stream = second.connect("home", "echo").await.unwrap();
    its.write_all(b"hello").await.unwrap();
    // A stream outlives its client.
    drop(second);

    echoes_for(&mut stream, 6).await;
    assert_eq!(ends.state().asked.len(), 1);
    assert!(given.load(Ordering::SeqCst) > 1);
    drop(first);
    echoes_for(&mut stream, 3).await;

    // Nobody asks for what a program let go of, though its app does not end it.
    drop(its);
    let app = app_of_ones_own(&ends).await;
    let third = ends.client_of("ann");
    drop(third.connect("home", "own").await.unwrap());
    let _apps = app.accept().await.unwrap();
    drop(stream);
    sleep(Duration::from_millis(500)).await;
    let before = ends.state().further.len();
    sleep(Duration::from_secs(6)).await;
    assert_eq!(ends.state().further.len(), before);
}

#[tokio::test]
async fn the_agent_asks_for_the_brokers_keys_when_a_grant_names_one_it_does_not_know() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let keys_asked = async || {
        let client = ends.another_client();
        client.connect("home", "echo").await.unwrap();
        ends.state().keys_asked
    };
    assert_eq!(keys_asked().await, 1);
    assert_eq!(keys_asked().await, 1);

    ends.state().shows = vec![1, 2];
    ends.state().signs_with = 2;
    assert_eq!(keys_asked().await, 2);
    assert_eq!(keys_asked().await, 2);
    ends.state().signs_with = 1;
    assert_eq!(keys_asked().await, 2);
}

#[tokio::test]
async fn the_agent_asks_again_for_a_further_grant_whatever_was_asked_for_before() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.add_app_service("sink").await;
    ends.client.connect("home", "echo").await.unwrap();

    // Another session has the keys asked for, and then there is one more.
    ends.state().shows = vec![1, 2];
    ends.state().signs_with = 2;
    let another = ends.another_client();
    another.connect("home", "echo").await.unwrap();
    ends.state().shows = vec![1, 2, 3];
    ends.state().signs_with = 3;

    ends.client.connect("home", "sink").await.unwrap();
    assert_eq!(ends.state().keys_asked, 3);
    assert_eq!(ends.state().asked.len(), 2);
}

#[tokio::test]
async fn a_grant_waits_while_the_broker_does_not_give_its_keys() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.state().keys_fail = 2;

    ends.client.connect("home", "echo").await.unwrap();

    assert_eq!(ends.state().keys_asked, 3);
    let told = ends.state().events.clone();
    let told = told.iter().filter(|it| matches!(it, Event::KeysUnknown(_)));
    // Once for all that fail alike.
    assert_eq!(told.count(), 1);
}

#[tokio::test]
async fn a_refusal_reaches_the_caller_with_the_agents_reason() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.state().grant_holds = -3600;

    let error = ends.client.connect("home", "echo").await.unwrap_err();

    assert_eq!(error, Error::Refused(Refusal::GrantExpired));
    assert_eq!(error.name(), "refused");
    assert_eq!(error.to_string(), "refused: grant expired");
    let refused = Event::SessionRefused("refused: grant expired".into());
    ends.event("refusal", |event| *event == refused).await;
}

#[tokio::test]
async fn a_service_that_the_device_does_not_have_is_refused_whatever_the_broker_says() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;

    // The grant is the broker's, for a service that the broker's copy has.
    let stream = ends.client.connect("home", "another").await.unwrap();

    let error = read_to_end(stream).await.unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::ConnectionRefused);
    let named = Error::of(&error).unwrap();
    assert_eq!(named, &Error::Refused(Refusal::ServiceUnknown));
    assert_eq!(error.to_string(), "refused: service unknown");
}

#[tokio::test]
async fn a_service_that_the_grant_is_not_for_is_refused() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.add_app_service("http").await;
    ends.state().grants = Some("http".into());

    let stream = ends.client.connect("home", "echo").await.unwrap();

    let error = read_to_end(stream).await.unwrap_err();
    let named = Error::of(&error).unwrap();
    assert_eq!(named, &Error::Refused(Refusal::ServiceNotAllowed));
}

#[tokio::test]
async fn a_service_unknown_at_a_shared_start_reaches_only_its_caller() {
    // The other caller asks for a grant of its own.
    refused_at_a_shared_start("another", None, Refusal::ServiceUnknown, &["echo"]).await;
}

#[tokio::test]
async fn a_service_not_allowed_at_a_shared_start_reaches_only_its_caller() {
    // The start's grant is for the other caller's service, which asks for none; the
    // refused caller asks for one again, and is given another that is not for its service.
    let granted = ["http"];
    refused_at_a_shared_start("http", Some("echo"), Refusal::ServiceNotAllowed, &granted).await;
}

/// Two callers start one session together, the first for a service that the agent
/// refuses. The agent refuses a service by its stream, once the session is open, so the
/// other caller reaches its own service through that session, and only the first is
/// refused, by its name. `granted` are the services of the further grants asked for.
async fn refused_at_a_shared_start(
    refused: &str,
    grants: Option<&str>,
    reason: Refusal,
    granted: &[&str],
) {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.add_app_service("http").await;
    ends.state().grants = grants.map(Into::into);

    let [a, b] = [refused, "echo"].map(|service| ends.client.connect("home", service));
    let (a, b) = tokio::join!(a, b);

    let mut b = b.unwrap();
    b.write_all(b"hello").await.unwrap();
    let mut answer = [0; 5];
    b.read_exact(&mut answer).await.unwrap();
    assert_eq!(&answer, b"hello");
    let error = read_to_end(a.unwrap()).await.unwrap_err();
    let named = Error::of(&error).unwrap();
    assert_eq!(named, &Error::Refused(reason));
    assert_eq!(named.name(), "refused");
    // The start was the refused service's, and the only one.
    let asked = ends.state().asked.clone();
    let services: Vec<_> = asked.iter().map(|it| &it["service"]).collect();
    assert_eq!(services, [refused]);
    let further = ends.state().further.clone();
    let further: Vec<_> = further.iter().map(|it| &it["service"]).collect();
    assert_eq!(further, granted);
}

#[tokio::test]
async fn a_session_says_the_encryption_protocol_that_its_tunnels_agent_prefers() {
    let (first, second) = (Protocol::NoiseIk, Protocol::NoiseIkHfs);
    for (reported, name, hybrid) in [
        ([&first, &second], "Noise_IK_25519_ChaChaPoly_SHA256", false),
        (
            [&second, &first],
            "Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256",
            true,
        ),
    ] {
        let ends = Ends::start().await;
        ends.add_app_service("echo").await;
        ends.state().reported = reported.map(Clone::clone).to_vec();

        let mut stream = ends.client.connect("home", "echo").await.unwrap();
        stream.write_all(b"hello").await.unwrap();
        let mut answer = [0; 5];
        stream.read_exact(&mut answer).await.unwrap();

        assert_eq!(&answer, b"hello");
        let encryption = stream.encryption();
        assert_eq!(encryption.protocol(), name);
        assert_eq!(encryption.is_hybrid(), hybrid);
    }
}

#[tokio::test]
async fn a_client_that_shares_no_encryption_protocol_with_a_tunnel_is_told_to_update_itself() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    // One of a later release's, which this client does not have.
    let later = "Noise_XXhfs_25519+MLKEM1024_ChaChaPoly_SHA256";
    ends.state().reported = vec![Protocol::Unknown(later.into())];

    let error = ends.client.connect("home", "echo").await.unwrap_err();

    assert_eq!(error, Error::Refused(Refusal::ProtocolUnsupported));
    assert_eq!(
        error.to_string(),
        "refused: protocol unsupported: the tunnel requires an encryption protocol that this \
         client does not have: update this client"
    );
}

#[tokio::test]
async fn what_the_broker_says_of_a_tunnel_reaches_the_caller_by_its_name() {
    let ends = Ends::start().await;
    for (status, code, expected, name) in [
        (
            409,
            "tunnel_offline",
            Error::TunnelOffline("why".into()),
            "tunnel offline",
        ),
        (
            404,
            "no_such_service",
            Error::NoSuchService("why".into()),
            "no such service",
        ),
        (
            409,
            "protocol_unsupported",
            Error::Refused(Refusal::ProtocolUnsupported),
            "refused",
        ),
    ] {
        let refusal = json!({"error": code, "message": "why"});
        ends.state().refusals.insert("/sessions", (status, refusal));

        let error = ends.client.connect("home", "echo").await.unwrap_err();

        assert_eq!(error, expected);
        assert_eq!(error.name(), name);
    }
}

#[tokio::test]
async fn a_tunnel_whose_agent_does_not_answer_is_offline() {
    let ends = Ends::start().await;
    ends.state().unserved = true;

    let error = ends.client.connect("home", "echo").await.unwrap_err();

    assert!(matches!(error, Error::TunnelOffline(_)), "{error}");
}

#[tokio::test]
async fn whoever_has_no_grant_is_closed_without_a_reason_and_the_device_knows_why() {
    let ends = Ends::with(impatient()).await;
    ends.add_app_service("echo").await;

    let (_link, mut driver, mut socket) = ends.bypassing(None).await;
    let mut asked = false;
    let closed = loop {
        match timeout(Duration::from_secs(10), driver.next(Some(&mut socket))).await {
            Ok(Happened::Event(event)) => asked |= matches!(event, tunnel::Event::Open { .. }),
            Ok(happened) => break happened,
            Err(_) => panic!("nothing closes it"),
        }
    };

    assert!(matches!(closed, Happened::Reconnect), "{closed:?}");
    assert!(!asked);
    let why = "the channel took too long to open";
    let refused = Event::SessionRefused(why.into());
    ends.event("refusal", |event| *event == refused).await;
    assert_closed_without_a_reason(&ends);
}

#[tokio::test]
async fn whoever_has_a_grant_that_is_not_the_brokers_is_closed_likewise() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.state().signs_with = 2;

    let error = ends.client.connect("home", "echo").await.unwrap_err();

    assert!(matches!(error, Error::SessionLost(_)), "{error}");
    let refused = |event: &Event| matches!(event, Event::SessionRefused(_));
    let refused = ends.event("refusal", refused).await;
    assert_eq!(
        refused.to_string(),
        "let nobody into a session: not a client the broker vouched for: a grant that is \
         not the broker's: it names a key that is not the broker's",
    );
    assert_closed_without_a_reason(&ends);
}

/// The last that the agent sent ends the session, and what it sent says no more than
/// that.
fn assert_closed_without_a_reason(ends: &Ends) {
    let crossed = ends.crossed();
    let messages = crossed.messages(false).into_iter();
    let messages: Vec<_> = messages.filter_map(Received::decode).collect();
    let last: Value = serde_json::from_slice(&messages.last().unwrap().payload).unwrap();
    assert_eq!(last["SessionState"], "Terminating");
    for part in ["refused", "grant", "key", "vouched", "too long"] {
        let says = messages.iter().any(|message| {
            let text = String::from_utf8_lossy(&message.payload);
            // What the handshake asks a client to do names a version of AWS's, and such.
            message.kind() != "input_stream_data" && text.contains(part)
        });
        assert!(!says, "{part}");
    }
}

#[tokio::test]
async fn a_session_has_the_services_that_the_device_decides_meanwhile() {
    let ends = Ends::start().await;
    let (link, mut driver, mut socket) = ends.bypassing(Some("echo")).await;
    let happened = driver.next(Some(&mut socket)).await;
    let opened = matches!(happened, Happened::Event(tunnel::Event::Open { .. }));
    assert!(opened, "{happened:?}");
    let driven = tokio::spawn(async move {
        loop {
            driver.next(Some(&mut socket)).await;
        }
    });

    ends.add_app_service("echo").await;
    let mut answer = [0; 5];
    let answered = async {
        // Until the agent's core is told.
        loop {
            let mut stream = link.open("echo").unwrap();
            stream.write_all(b"hello").await.unwrap();
            if stream.read_exact(&mut answer).await.is_ok() {
                return;
            }
        }
    };
    let answered = timeout(Duration::from_secs(10), answered).await;
    answered.expect("the session has the services that it had");
    assert_eq!(&answer, b"hello");

    // The core is not told yet, and the device's list is what counts.
    ends.unmaps("echo");
    let mut stream = link.open("echo").unwrap();
    let error = stream.read(&mut answer).await.unwrap_err();
    let error = error.get_ref().unwrap().downcast_ref::<StreamError>();
    assert_eq!(error, Some(&StreamError::Refused(Refusal::ServiceUnknown)));
    driven.abort();
}

#[tokio::test]
async fn each_end_gives_its_core_the_systems_randomness_and_the_real_time() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let millis = || {
        let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        u64::try_from(since.as_millis()).unwrap()
    };
    let began = millis();
    for client in [ends.another_client(), ends.another_client()] {
        client.connect("home", "echo").await.unwrap();
    }

    for by_client in [true, false] {
        let crossed = ends.crossed();
        let messages = crossed.messages(by_client);
        assert!(messages.len() > 4);
        // Where AWS's protocol has a message's date, and its id.
        let dates = messages.iter().map(|it| it[40..48].try_into().unwrap());
        let dates: Vec<_> = dates.map(u64::from_be_bytes).collect();
        assert!(dates.iter().all(|date| (began..=millis()).contains(date)));
        let mut ids = HashMap::new();
        for message in &messages {
            // One that is sent again has the same.
            let known = ids.insert(&message[64..80], &message[48..56]);
            assert!(known.is_none_or(|known| known == &message[48..56]));
        }
        assert!(ids.len() > 4);
    }
    let asked = ends.state().asked.clone();
    assert_ne!(asked[0]["client_key"], asked[1]["client_key"]);
}

#[tokio::test]
async fn a_stream_whose_session_is_gone_says_so_at_both_ends() {
    let ends = Ends::start().await;
    let app = TcpListener::bind("127.0.0.1:0").await.unwrap();
    ends.add_service("app", &app.local_addr().unwrap().to_string());
    let mut stream = ends.client.connect("home", "app").await.unwrap();
    stream.write_all(b"hello").await.unwrap();
    let (mut connection, _) = app.accept().await.unwrap();
    let mut had = [0; 5];
    connection.read_exact(&mut had).await.unwrap();

    ends.end_sessions();

    let error = read_to_end(stream).await.unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::ConnectionAborted);
    let named = Error::of(&error).unwrap();
    assert!(matches!(named, Error::SessionLost(_)), "{named}");
    // The app does not take it for the end of what it is sent.
    let error = connection.read(&mut had).await.unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::ConnectionReset);
}

#[tokio::test]
async fn a_stream_whose_tunnel_is_removed_says_that_its_session_was_terminated() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let (link, mut driver, mut socket) = ends.bypassing(Some("echo")).await;
    let happened = driver.next(Some(&mut socket)).await;
    let opened = matches!(happened, Happened::Event(tunnel::Event::Open { .. }));
    assert!(opened, "{happened:?}");
    let mut stream = link.open("echo").unwrap();
    let mut answer = [0; 5];
    let echoed = async {
        stream.write_all(b"hello").await.unwrap();
        stream.read_exact(&mut answer).await.unwrap();
    };
    driving(&mut driver, &mut socket, echoed).await;
    assert_eq!(&answer, b"hello");

    driver.handle(tunnel::Input::Message(terminated().into()));

    let ended = ended(&mut driver, &mut socket).await;
    let said = "the session was terminated in AWS";
    assert_eq!(ended.to_string(), said);
    let error = stream.read(&mut answer).await.unwrap_err();
    assert_eq!(
        StreamError::of(&error),
        Some(&StreamError::Lost(said.into()))
    );
}

#[tokio::test]
async fn a_stream_of_a_session_that_its_client_closed_says_so() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let (link, mut driver, mut socket) = ends.bypassing(Some("echo")).await;
    let happened = driver.next(Some(&mut socket)).await;
    let opened = matches!(happened, Happened::Event(tunnel::Event::Open { .. }));
    assert!(opened, "{happened:?}");
    let mut stream = link.open("echo").unwrap();
    let mut answer = [0; 5];
    let echoed = async {
        stream.write_all(b"hello").await.unwrap();
        stream.read_exact(&mut answer).await.unwrap();
    };
    driving(&mut driver, &mut socket, echoed).await;

    link.close();

    ended(&mut driver, &mut socket).await;
    let error = stream.read(&mut answer).await.unwrap_err();
    let said = StreamError::Lost("this end closed it".into());
    assert_eq!(StreamError::of(&error), Some(&said));
}

/// Carries a session until it ends, and says why.
async fn ended(
    driver: &mut zae_tunnel_native::driver::Driver,
    socket: &mut zae_tunnel_native::WebSocket,
) -> tunnel::Error {
    let ended = async {
        loop {
            if let Happened::Ended(error) = driver.next(Some(&mut *socket)).await {
                return error;
            }
        }
    };
    let ended = timeout(Duration::from_secs(20), ended).await;
    ended.expect("the session does not end")
}

/// Carries a session until something is done. A driver's turn may be dropped.
async fn driving<T>(
    driver: &mut zae_tunnel_native::driver::Driver,
    socket: &mut zae_tunnel_native::WebSocket,
    done: impl Future<Output = T>,
) -> T {
    let done = timeout(Duration::from_secs(20), done);
    tokio::pin!(done);
    loop {
        tokio::select! {
            done = &mut done => return done.expect("it is not done"),
            _ = driver.next(Some(socket)) => {}
        }
    }
}

/// What AWS's service sends a session's client as the session is terminated, as the broker
/// terminates each session of a tunnel that it removes (`removal` in
/// `crates/zae-tunnel-broker/src/lib.rs`): a `channel_closed` with no words
/// (`docs/research/2026-12-04-aws-session-behaviour.md`, fact 10). The rest of the payload
/// is as AWS sent one to an agent of ours (`CLOSED` in
/// `crates/zae-tunnel-core/tests/control.rs`); nobody checks the digest.
fn terminated() -> Vec<u8> {
    let payload = br#"{"MessageType":"channel_closed","SchemaVersion":1,"SessionId":"session-1","Output":""}"#;
    let mut message = 116u32.to_be_bytes().to_vec();
    message.extend(format!("{:<32}", "channel_closed").bytes());
    message.extend(1u32.to_be_bytes());
    message.extend(zae_tunnel_native::driver::now().get().to_be_bytes());
    // Its sequence number and its flags, its id, its digest and the type of its payload.
    message.extend([0; 16]);
    message.extend([7; 16]);
    message.extend([0; 36]);
    message.extend(u32::try_from(payload.len()).unwrap().to_be_bytes());
    message.extend(payload);
    message
}

#[tokio::test]
async fn the_end_of_an_app_is_the_end_of_its_stream() {
    let ends = Ends::start().await;
    let app = TcpListener::bind("127.0.0.1:0").await.unwrap();
    ends.add_service("app", &app.local_addr().unwrap().to_string());

    let mut stream = ends.client.connect("home", "app").await.unwrap();
    stream.write_all(b"hello").await.unwrap();
    let (mut connection, _) = app.accept().await.unwrap();
    connection.write_all(b"bye").await.unwrap();
    connection.shutdown().await.unwrap();
    let mut had = Vec::new();
    stream.read_to_end(&mut had).await.unwrap();
    assert_eq!(had, b"bye");
    // It takes more all the same, as a connection does.
    stream.write_all(b" there").await.unwrap();
    stream.shutdown().await.unwrap();
    had.clear();
    connection.read_to_end(&mut had).await.unwrap();
    assert_eq!(had, b"hello there");

    // One that breaks off is no end.
    let mut stream = ends.client.connect("home", "app").await.unwrap();
    stream.write_all(b"hello").await.unwrap();
    let (connection, _) = app.accept().await.unwrap();
    connection.set_zero_linger().unwrap();
    drop(connection);
    let error = read_to_end(stream).await.unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::ConnectionReset);

    // Nor is one that nobody takes.
    drop(app);
    let stream = ends.client.connect("home", "app").await.unwrap();
    let error = read_to_end(stream).await.unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::ConnectionReset);
}

#[tokio::test]
async fn what_a_program_wrote_arrives_after_it_let_go_of_the_stream() {
    let ends = Ends::start().await;
    let app = TcpListener::bind("127.0.0.1:0").await.unwrap();
    ends.add_service("app", &app.local_addr().unwrap().to_string());
    let client = ends.another_client();
    let mut stream = client.connect("home", "app").await.unwrap();
    stream.write_all(b"first").await.unwrap();
    let (mut connection, _) = app.accept().await.unwrap();
    // As much as there is room for, and some of it goes no further yet.
    let written = 5 + fill(&mut stream).await;
    drop((stream, client));

    let mut had = Vec::new();
    let read = timeout(Duration::from_secs(20), connection.read_to_end(&mut had)).await;
    read.unwrap().unwrap();
    assert_eq!(had.len(), written);
    // And then nobody uses the session any more.
    let ended = |event: &Event| matches!(event, Event::SessionEnded(_));
    ends.event("end of the session", ended).await;
}

#[tokio::test]
async fn an_app_that_does_not_read_holds_back_whoever_writes() {
    let ends = Ends::start().await;
    let app = TcpListener::bind("127.0.0.1:0").await.unwrap();
    ends.add_service("app", &app.local_addr().unwrap().to_string());
    let mut stream = ends.client.connect("home", "app").await.unwrap();
    stream.write_all(b"first").await.unwrap();
    let (mut connection, _) = app.accept().await.unwrap();

    let written = 5 + fill(&mut stream).await;
    let piece = payload(64 * 1024);
    // What was taken is all there, and more is once there is room.
    let reading = tokio::spawn(async move {
        let mut had = Vec::new();
        connection.read_to_end(&mut had).await.unwrap();
        had.len()
    });
    stream.write_all(&piece).await.unwrap();
    stream.shutdown().await.unwrap();
    assert_eq!(reading.await.unwrap(), written + piece.len());
}

/// Writes until nothing is taken, and gives how much was.
async fn fill(stream: &mut zae_tunnel_client::Stream) -> usize {
    let piece = payload(64 * 1024);
    let mut written = 0;
    let began = Instant::now();
    while let Ok(wrote) = timeout(Duration::from_secs(1), stream.write(&piece)).await {
        written += wrote.unwrap();
        assert!(began.elapsed() < Duration::from_secs(30), "{written} bytes");
    }
    written
}

/// What agents' cores wait for is not waited for long.
fn impatient() -> Settings {
    let mut settings = settings();
    settings.tunnel.handshake_timeout = Duration::from_millis(500);
    settings
}

async fn read_to_end(mut stream: zae_tunnel_client::Stream) -> io::Result<Vec<u8>> {
    let mut had = Vec::new();
    let read = timeout(Duration::from_secs(20), stream.read_to_end(&mut had)).await;
    read.expect("it has no end")?;
    Ok(had)
}

/// A listener that leads to a service of the tunnel.
async fn listen(client: &Client, service: &str) -> Listener {
    let options = ListenOptions::default();
    client.listen("home", service, options).await.unwrap()
}

/// What an HTTP client that knows nothing of any tunnel gets at a listener.
async fn fetch(listener: &Listener, path: &str) -> String {
    let mut connection = TcpStream::connect(listener.local_addr()).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nhost: app\r\nconnection: close\r\n\r\n");
    connection.write_all(request.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    let read = timeout(Duration::from_secs(20), connection.read_to_end(&mut answer));
    read.await.expect("it has no end").unwrap();
    String::from_utf8_lossy(&answer).into_owned()
}

#[tokio::test]
async fn one_call_listens_for_several_services_in_one_session() {
    let ends = Ends::start().await;
    ends.add_app_service("http").await;
    ends.add_app_service("echo").await;
    let at = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = at.local_addr().unwrap().port();
    drop(at);

    let wanted = [
        ("http", ListenOptions::default().port(port)),
        ("echo", ListenOptions::default()),
    ];
    let listeners = ends.client.listen_all("home", wanted).await.unwrap();

    let services: Vec<_> = listeners.iter().map(Listener::service).collect();
    assert_eq!(services, ["http", "echo"]);
    assert_eq!(listeners[0].local_addr().port(), port);
    assert_eq!(ends.state().checked.len(), 2);
    assert_eq!(ends.state().asked, [] as [Value; 0]);
    let answer = fetch(&listeners[0], "/source/24").await;
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
    let mut echo = TcpStream::connect(listeners[1].local_addr()).await.unwrap();
    echo.write_all(b"one").await.unwrap();
    let mut back = [0; 3];
    timeout(Duration::from_secs(20), echo.read_exact(&mut back))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&back, b"one");
    assert_eq!(ends.state().asked.len(), 1);
}

#[tokio::test]
async fn where_one_port_of_a_call_is_taken_none_is_left_open() {
    let ends = Ends::start().await;
    let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let free = at.local_addr().unwrap().port();
    drop(at);

    let wanted = [
        ("http", ListenOptions::default().port(free)),
        ("echo", ListenOptions::default()),
        (
            "web",
            ListenOptions::default().port(taken.local_addr().unwrap().port()),
        ),
    ];
    let error = ends.client.listen_all("home", wanted).await.unwrap_err();

    assert!(matches!(error, Error::PortUnavailable(_)), "{error}");
    // The port that was open is free again at once.
    TcpListener::bind(("127.0.0.1", free)).await.unwrap();

    // Nor where the broker refuses one, which is asked before any port opens.
    let none = json!({"error": "no_such_service", "message": "you have none"});
    ends.state().refusals.insert("/check", (404, none));
    let wanted = [("http", ListenOptions::default().port(free))];
    let error = ends.client.listen_all("home", wanted).await.unwrap_err();
    assert_eq!(error, Error::NoSuchService("you have none".into()));
    TcpListener::bind(("127.0.0.1", free)).await.unwrap();
}

#[tokio::test]
async fn a_listener_that_is_closed_listens_no_more_once_close_returns() {
    let ends = Ends::start().await;
    let wanted = [("http", ListenOptions::default())];
    let mut listeners = ends.client.listen_all("home", wanted).await.unwrap();
    let listener = listeners.remove(0);
    let port = listener.local_addr().port();

    listener.close().await;

    // Nothing takes a connection there, with nothing awaited in between that would let
    // the runtime finish what was left to it, as it would after a drop.
    std::net::TcpStream::connect(("127.0.0.1", port)).unwrap_err();
    TcpListener::bind(("127.0.0.1", port)).await.unwrap();
}

#[tokio::test]
async fn software_that_cannot_be_changed_reaches_an_app_on_a_device_through_a_listener() {
    let ends = Ends::start().await;
    ends.add_app_service("http").await;

    let listener = listen(&ends.client, "http").await;
    // Whatever has the port to itself before anything is connected to it.
    sleep(Duration::from_millis(200)).await;
    assert_eq!(ends.state().checked.len(), 1);
    assert_eq!(ends.state().asked, [] as [Value; 0]);

    let answer = fetch(&listener, "/source/24").await;

    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
    assert!(answer.contains("\u{1}\0\0\0\0\0\0\0\u{2}"), "{answer}");
    assert_eq!(ends.state().asked.len(), 1);
}

/// The errors that a listener reports.
#[derive(Clone, Default)]
struct Reported(Arc<Mutex<Vec<Error>>>);

impl Reported {
    fn options(&self) -> ListenOptions {
        let reported = self.0.clone();
        ListenOptions::default().on_error(move |error| reported.lock().unwrap().push(error))
    }

    /// What there is once there are so many.
    async fn all(&self, count: usize) -> Vec<Error> {
        let there = async {
            while self.0.lock().unwrap().len() < count {
                sleep(Duration::from_millis(10)).await;
            }
        };
        let there = timeout(Duration::from_secs(20), there).await;
        let all = self.0.lock().unwrap().clone();
        there.unwrap_or_else(|_| panic!("only {all:?}"));
        all
    }
}

/// What becomes of a connection that nothing more is written to.
async fn end_of(connection: &mut TcpStream) -> io::ErrorKind {
    let mut rest = Vec::new();
    let read = timeout(Duration::from_secs(20), connection.read_to_end(&mut rest));
    let read = read.await.expect("it has no end");
    read.expect_err("it ended as if it were whole").kind()
}

#[tokio::test]
async fn on_an_error_a_listener_closes_the_apps_connection_and_reports_it() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let reported = Reported::default();
    let options = reported.options();
    let listener = ends.client.listen("home", "echo", options).await.unwrap();
    let connect = async || TcpStream::connect(listener.local_addr()).await.unwrap();

    // The broker starts no session.
    let refusal = json!({"error": "tunnel_offline", "message": "why"});
    ends.state().refusals.insert("/sessions", (409, refusal));
    let refused = end_of(&mut connect().await).await;
    assert_eq!(refused, io::ErrorKind::ConnectionReset);
    let mut expected = vec![Error::TunnelOffline("why".into())];
    assert_eq!(reported.all(1).await, expected);

    // The agent refuses the stream.
    ends.unmaps("echo");
    let refused = end_of(&mut connect().await).await;
    assert_eq!(refused, io::ErrorKind::ConnectionReset);
    expected.push(Error::Refused(Refusal::ServiceUnknown));
    assert_eq!(reported.all(2).await, expected);

    // The session is lost under a connection.
    ends.add_app_service("echo").await;
    let mut connection = connect().await;
    connection.write_all(b"hello").await.unwrap();
    let mut answer = [0; 5];
    connection.read_exact(&mut answer).await.unwrap();
    ends.end_sessions();
    let lost = end_of(&mut connection).await;
    assert_eq!(lost, io::ErrorKind::ConnectionReset);
    let last = reported.all(3).await.pop().unwrap();
    assert!(matches!(last, Error::SessionLost(_)), "{last}");

    // The listener goes on.
    let mut connection = connect().await;
    connection.write_all(b"hello").await.unwrap();
    connection.shutdown().await.unwrap();
    let mut answer = Vec::new();
    connection.read_to_end(&mut answer).await.unwrap();
    assert_eq!(answer, b"hello");
    assert_eq!(reported.all(3).await.len(), 3);
}

/// An app on the device, for a test to act as.
async fn app_of_ones_own(ends: &Ends) -> TcpListener {
    let app = TcpListener::bind("127.0.0.1:0").await.unwrap();
    ends.add_service("own", &app.local_addr().unwrap().to_string());
    app
}

/// Both ends of a connection that goes through a listener, each of which the other's
/// bytes reach.
async fn through(listener: &Listener, app: &TcpListener) -> (TcpStream, TcpStream) {
    let mut here = TcpStream::connect(listener.local_addr()).await.unwrap();
    here.write_all(b"ping").await.unwrap();
    let (mut there, _) = timeout(Duration::from_secs(20), app.accept())
        .await
        .expect("nothing came")
        .unwrap();
    let mut piece = [0; 4];
    there.read_exact(&mut piece).await.unwrap();
    there.write_all(&piece).await.unwrap();
    here.read_exact(&mut piece).await.unwrap();
    (here, there)
}

#[tokio::test]
async fn what_becomes_of_one_end_of_a_connection_becomes_of_the_other() {
    let ends = Ends::start().await;
    let app = app_of_ones_own(&ends).await;
    let reported = Reported::default();
    let options = reported.options();
    let listener = ends.client.listen("home", "own", options).await.unwrap();

    // One way ends before the other.
    let (mut here, mut there) = through(&listener, &app).await;
    here.shutdown().await.unwrap();
    let mut rest = Vec::new();
    there.read_to_end(&mut rest).await.unwrap();
    there.write_all(b"pong").await.unwrap();
    drop(there);
    here.read_to_end(&mut rest).await.unwrap();
    assert_eq!(rest, b"pong");

    // The session is lost after the way here ended, with nothing on the other.
    let (mut here, mut there) = through(&listener, &app).await;
    there.shutdown().await.unwrap();
    assert_eq!(here.read(&mut [0]).await.unwrap(), 0);
    ends.end_sessions();
    let lost = reported.all(1).await;
    assert!(matches!(lost[..], [Error::SessionLost(_)]), "{lost:?}");
    // Not every system tells of it before something is sent.
    let gone = async {
        while here.write_all(b"ping").await.is_ok() {
            sleep(Duration::from_millis(10)).await;
        }
    };
    timeout(Duration::from_secs(20), gone)
        .await
        .expect("it is still there");

    // The app on the device breaks off.
    let (mut here, there) = through(&listener, &app).await;
    there.set_zero_linger().unwrap();
    drop(there);
    assert_eq!(end_of(&mut here).await, io::ErrorKind::ConnectionReset);

    // The software here does.
    let (here, mut there) = through(&listener, &app).await;
    here.set_zero_linger().unwrap();
    drop(here);
    assert_eq!(end_of(&mut there).await, io::ErrorKind::ConnectionReset);

    assert_eq!(reported.all(1).await.len(), 1);
}

#[tokio::test]
async fn listeners_and_streams_to_two_services_of_a_tunnel_share_one_session() {
    let ends = Ends::start().await;
    ends.add_app_service("http").await;
    ends.add_app_service("echo").await;
    let http = listen(&ends.client, "http").await;
    let echo = listen(&ends.client, "echo").await;
    let another = listen(&ends.client, "echo").await;
    assert_eq!(ends.state().asked, [] as [Value; 0]);

    for _ in 0..2 {
        assert!(fetch(&http, "/source/24").await.starts_with("HTTP/1.1 200"));
        for listener in [&echo, &another] {
            let mut connection = TcpStream::connect(listener.local_addr()).await.unwrap();
            echoes(&mut connection).await;
        }
        for service in ["echo", "http"] {
            let mut stream = ends.client.connect("home", service).await.unwrap();
            stream.write_all(b"GET / HTTP/1.0\r\n\r\n").await.unwrap();
            let mut piece = [0; 4];
            stream.read_exact(&mut piece).await.unwrap();
        }
    }

    let state = ends.state();
    assert_eq!(state.asked.len(), 1);
    assert_eq!(state.asked[0]["service"], "http");
    let further = json!({"session": "session-1", "service": "echo"});
    assert_eq!(state.further, [further]);
}

/// Sees that the app at the other end of a connection answers.
async fn echoes(connection: &mut TcpStream) {
    connection.write_all(b"hello").await.unwrap();
    let mut answer = [0; 5];
    let read = timeout(Duration::from_secs(20), connection.read_exact(&mut answer));
    read.await.expect("it does not answer").unwrap();
    assert_eq!(&answer, b"hello");
}

#[tokio::test]
async fn a_port_is_gone_with_its_listener_and_what_was_connected_goes_on() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let listener = listen(&ends.client, "echo").await;
    let address = listener.local_addr();
    let mut connection = TcpStream::connect(address).await.unwrap();
    echoes(&mut connection).await;

    drop(listener);

    let gone = async {
        while TcpStream::connect(address).await.is_ok() {
            sleep(Duration::from_millis(10)).await;
        }
    };
    let gone = timeout(Duration::from_secs(20), gone).await;
    gone.expect("the port is there");
    echoes(&mut connection).await;
}

/// How long a transfer of this many bytes takes to the app's sink, and their content.
async fn sends(client: &Client, bytes: usize) -> Duration {
    let sent = payload(bytes);
    let mut stream = client.connect("home", "sink").await.unwrap();
    let began = Instant::now();
    let head = format!("{bytes}\n");
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(&sent).await.unwrap();
    let report = read_to_end(stream).await.unwrap();
    assert!(report.starts_with(head.trim_end().as_bytes()), "{report:?}");
    began.elapsed()
}

fn per_second(bytes: u64) -> Option<NonZeroU64> {
    NonZeroU64::new(bytes)
}

/// Whether a time is what a cap implies for so many bytes, which a busy machine makes
/// longer, and the bytes that go at once shorter.
#[track_caller]
fn is_at(cap: u64, bytes: usize, took: Duration) {
    let expected = Duration::from_millis(bytes as u64 * 1000 / cap);
    let least = expected.saturating_sub(Duration::from_millis(150));
    assert!(took >= least, "{took:?} and not {expected:?}");
    assert!(took <= expected * 2, "{took:?} and not {expected:?}");
}

#[tokio::test]
async fn a_client_sends_at_its_cap_which_it_changes_while_its_session_runs() {
    let ends = Ends::start().await;
    ends.add_app_service("sink").await;
    let client = ends.another_client();
    let uncapped = sends(&client, 600_000).await;

    client.set_rate_cap(per_second(200_000));
    is_at(200_000, 300_000, sends(&client, 300_000).await);
    client.clone().set_rate_cap(per_second(400_000));
    is_at(400_000, 600_000, sends(&client, 600_000).await);
    client.set_rate_cap(None);
    let lifted = sends(&client, 600_000).await;

    for took in [uncapped, lifted] {
        assert!(took < Duration::from_secs(1), "{took:?}");
    }
    assert_eq!(ends.state().asked.len(), 1);

    // One that is set before there is a session.
    let client = ends.another_client();
    client.set_rate_cap(per_second(200_000));
    is_at(200_000, 300_000, sends(&client, 300_000).await);
}

#[tokio::test]
async fn a_session_that_clients_share_has_the_lowest_of_their_caps() {
    let ends = Ends::start().await;
    ends.add_app_service("sink").await;
    let (first, second) = (ends.client_of("person-1"), ends.client_of("person-1"));
    let uncapped = || async {
        let took = sends(&first, 300_000).await;
        assert!(took < Duration::from_secs(1), "{took:?}");
    };

    first.set_rate_cap(per_second(10_000_000));
    uncapped().await;
    second.set_rate_cap(per_second(200_000));
    uncapped().await;
    let stream = second.connect("home", "sink").await.unwrap();
    is_at(200_000, 300_000, sends(&first, 300_000).await);

    // A client's cap lasts as long as it does, and its streams.
    drop(second);
    is_at(200_000, 300_000, sends(&first, 300_000).await);
    drop(stream);
    uncapped().await;
    assert_eq!(ends.state().asked.len(), 1);
}

/// How long a transfer of this many bytes takes from the app's source.
async fn receives(client: &Client, bytes: usize) -> Duration {
    let mut stream = client.connect("home", "source").await.unwrap();
    let began = Instant::now();
    let head = format!("{bytes}\n");
    stream.write_all(head.as_bytes()).await.unwrap();
    let content = read_to_end(stream).await.unwrap();
    assert_eq!(content.len(), bytes);
    began.elapsed()
}

#[tokio::test]
async fn a_device_sends_at_the_cap_of_its_configuration_which_changes_while_a_session_runs() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("agent.json");
    let configuration = Configuration::new(file.clone());
    let ends = Ends::with(Settings {
        configuration: configuration.clone(),
        ..settings()
    })
    .await;
    ends.add_app_service("source").await;
    ends.add_app_service("sink").await;
    let uncapped = receives(&ends.client, 600_000).await;

    std::fs::write(&file, r#"{"rate_cap": 200000}"#).unwrap();
    configuration.look();
    is_at(200_000, 300_000, receives(&ends.client, 300_000).await);
    // It is for what the device sends.
    let the_other_way = sends(&ends.client, 600_000).await;
    std::fs::write(&file, r#"{"rate_cap": 400000}"#).unwrap();
    configuration.look();
    is_at(400_000, 600_000, receives(&ends.client, 600_000).await);
    // A session that starts now, to another client.
    let another = ends.another_client();
    is_at(400_000, 600_000, receives(&another, 600_000).await);
    std::fs::remove_file(&file).unwrap();
    configuration.look();
    let lifted = receives(&ends.client, 600_000).await;

    for took in [uncapped, the_other_way, lifted] {
        assert!(took < Duration::from_secs(1), "{took:?}");
    }
    assert_eq!(ends.state().asked.len(), 2);
}

#[tokio::test]
async fn the_example_times_a_transfer_each_way_under_the_caps_of_both_ends() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("agent.json");
    std::fs::write(&file, r#"{"rate_cap": 200000}"#).unwrap();
    let configuration = Configuration::new(file);
    configuration.look();
    let ends = Ends::with(Settings {
        configuration,
        ..settings()
    })
    .await;
    ends.add_app_service("sink").await;
    ends.add_app_service("source").await;
    let token = || async { Ok(AccessToken::new("the-access-token")) };
    let broker = ends.client.broker();

    let capped = transfer(
        broker,
        token,
        "home",
        "sink",
        "source",
        300_000,
        per_second(400_000),
    );
    let capped = capped.await.unwrap();

    is_at(400_000, 300_000, capped.sent);
    is_at(200_000, 300_000, capped.received);
    let shown = capped.to_string();
    let lines: Vec<_> = shown.lines().collect();
    assert!(lines[0].starts_with("sent 300000 bytes in "), "{shown}");
    assert!(lines[1].starts_with("received 300000 bytes in "), "{shown}");
    assert!(lines[0].ends_with(" bytes a second"), "{shown}");
    // To the sink, with no cap of the client's.
    let uncapped = transfer(broker, token, "home", "sink", "source", 600_000, None);
    let Transferred { sent, .. } = uncapped.await.unwrap();
    assert!(sent < Duration::from_secs(1), "{sent:?}");
    // What the source sends is checked: how much, and what.
    let wrong = transfer(broker, token, "home", "sink", "sink", 1000, None).await;
    assert!(matches!(wrong, Err(Error::SessionLost(_))), "{wrong:?}");
    let app = app_of_ones_own(&ends).await;
    tokio::spawn(async move {
        let (mut connection, _) = app.accept().await.unwrap();
        connection.write_all(&[0; 1000]).await.unwrap();
    });
    let wrong = transfer(broker, token, "home", "sink", "own", 1000, None).await;
    assert!(matches!(wrong, Err(Error::SessionLost(_))), "{wrong:?}");
}

#[test]
fn a_transfer_is_shown_with_its_rate_each_way() {
    let transferred = Transferred {
        bytes: 10_000_000,
        sent: Duration::from_millis(10_020),
        received: Duration::from_millis(9_950),
    };

    assert_eq!(
        transferred.to_string(),
        "sent 10000000 bytes in 10.02 s: 998004 bytes a second\n\
         received 10000000 bytes in 9.95 s: 1005025 bytes a second"
    );
}
