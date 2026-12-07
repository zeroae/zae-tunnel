//! What becomes of a session whose connection is lost, and how one ends.

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::{sleep, timeout},
};
use zae_tunnel_agent::Event;
use zae_tunnel_client::{AccessToken, Client, Error, Stream};

use crate::{
    Reported, app_of_ones_own, end_of,
    ends::{Ends, payload, settings, token},
    listen, read_to_end, through,
};

const PATIENCE: Duration = Duration::from_secs(40);

/// Sends so much both ways at once, through a connection whose other end is there, and
/// sees that it arrives whole. `meanwhile` is done while it is under way.
async fn transfer(
    (here, there): &mut (TcpStream, TcpStream),
    length: usize,
    meanwhile: impl Future<Output = ()>,
) {
    let bytes = payload(length);
    let (mut from_here, mut to_here) = here.split();
    let (mut from_there, mut to_there) = there.split();
    let mut arrived = [vec![0; length], vec![0; length]];
    let [up, down] = &mut arrived;
    let moved = async {
        tokio::join!(
            async { to_here.write_all(&bytes).await.unwrap() },
            async { to_there.write_all(&bytes).await.unwrap() },
            async { from_there.read_exact(up).await.map(drop).unwrap() },
            async { from_here.read_exact(down).await.map(drop).unwrap() },
            meanwhile,
        );
    };
    timeout(PATIENCE, moved).await.expect("it does not go on");
    assert!(arrived.iter().all(|arrived| *arrived == bytes));
}

async fn answers(stream: &mut Stream) -> bool {
    let mut answer = [0; 5];
    let answered = async {
        stream.write_all(b"hello").await?;
        stream.read_exact(&mut answer).await
    };
    let answered = timeout(PATIENCE, answered).await;
    answered.expect("it does not answer").is_ok()
}

#[tokio::test]
async fn a_transfer_goes_on_where_it_was_each_time_the_connections_are_lost() {
    let ends = Ends::start().await;
    let app = app_of_ones_own(&ends).await;
    let reported = Reported::default();
    let options = reported.options();
    let listener = ends.client.listen("home", "own", options).await.unwrap();
    let mut connection = through(&listener, &app).await;

    transfer(&mut connection, 32 << 20, async {
        for lost in 1..=3 {
            let so_far = ends.crossed().bytes();
            ends.until("under way", |state| {
                state.crossed().bytes() > so_far + (4 << 20)
            })
            .await;
            ends.drop_connections();
            ends.until("resumed", |state| state.resumed.len() == lost)
                .await;
        }
    })
    .await;

    // In the one session, of which the app's connection at either end saw nothing.
    let state = ends.state();
    assert_eq!(state.asked.len(), 1);
    assert_eq!(state.resumed, vec![json!({"session": "session-1"}); 3]);
    assert_eq!(state.terminated, [] as [Value; 0]);
    assert!(reported.0.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_transfer_goes_on_after_a_network_that_carries_nothing_for_a_while() {
    let ends = Ends::start().await;
    let app = app_of_ones_own(&ends).await;
    let listener = listen(&ends.client, "own").await;
    let mut connection = through(&listener, &app).await;

    transfer(&mut connection, 16 << 20, async {
        ends.until("under way", |state| state.crossed().bytes() > 4 << 20)
            .await;
        ends.hold();
        // No end is told: each finds out by itself.
        ends.until("resumed", |state| !state.resumed.is_empty())
            .await;
        sleep(Duration::from_secs(2)).await;
        ends.release();
    })
    .await;

    assert_eq!(ends.state().asked.len(), 1);
}

#[tokio::test]
async fn a_client_asks_again_for_another_connection_until_there_is_one() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let mut stream = ends.client.connect("home", "echo").await.unwrap();
    assert!(answers(&mut stream).await);

    // The broker is there again later.
    let unavailable = json!({"error": "unavailable", "message": "why"});
    ends.state().refusals.insert("/resume", (503, unavailable));
    ends.drop_connections();
    let dropped = Instant::now();

    assert!(answers(&mut stream).await);
    assert!(dropped.elapsed() >= Duration::from_secs(1));
    assert_eq!(ends.state().resumed.len(), 2);

    // And nothing is asked for once there is one.
    sleep(Duration::from_secs(3)).await;
    assert_eq!(ends.state().resumed.len(), 2);
    assert_eq!(ends.state().asked.len(), 1);
}

/// A broker that does not take the access token for now, as when it has just run out
/// and the app is getting another, does not lose the session: the agent still has it.
#[tokio::test]
async fn a_client_asks_again_for_another_connection_after_the_broker_does_not_take_its_token() {
    for status in [401, 403] {
        let ends = Ends::start().await;
        ends.add_app_service("echo").await;
        let mut stream = ends.client.connect("home", "echo").await.unwrap();
        assert!(answers(&mut stream).await);

        let refused = json!({"message": "Unauthorized"});
        ends.state().refusals.insert("/resume", (status, refused));
        ends.drop_connections();

        assert!(answers(&mut stream).await, "after {status}");
        let state = ends.state();
        assert_eq!(state.resumed.len(), 2);
        assert_eq!(state.asked.len(), 1);
        assert_eq!(state.terminated, [] as [Value; 0]);
    }
}

#[tokio::test]
async fn a_session_that_the_broker_does_not_have_any_more_is_lost_and_a_fresh_one_starts() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let mut stream = ends.client.connect("home", "echo").await.unwrap();
    assert!(answers(&mut stream).await);

    let gone = json!({"error": "no_such_session", "message": "why"});
    ends.state().refusals.insert("/resume", (404, gone));
    ends.drop_connections();

    let error = read_to_end(stream).await.unwrap_err();
    assert!(matches!(Error::of(&error), Some(Error::SessionLost(_))));
    // There is nothing to ask the broker to end.
    let mut stream = ends.client.connect("home", "echo").await.unwrap();
    assert!(answers(&mut stream).await);
    assert_eq!(ends.state().asked.len(), 2);
    assert_eq!(ends.state().terminated, [] as [Value; 0]);
}

#[tokio::test]
async fn the_broker_ends_a_session_that_is_over_when_its_client_asks_to_resume_it() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let mut stream = ends.client.connect("home", "echo").await.unwrap();
    assert!(answers(&mut stream).await);

    ends.end_sessions();

    let error = read_to_end(stream).await.unwrap_err();
    assert!(matches!(Error::of(&error), Some(Error::SessionLost(_))));
    ends.client.close().await;
    // The broker ended it as it answered the resume, so the client asks for no end.
    let state = ends.state();
    assert_eq!(state.resumed, [json!({"session": "session-1"})]);
    assert_eq!(state.ended, ["session-1"]);
    assert_eq!(state.terminated, [] as [Value; 0]);
}

#[tokio::test]
async fn a_session_ended_from_outside_loses_a_listeners_connections_and_the_port_stays() {
    let ends = Ends::start().await;
    let app = app_of_ones_own(&ends).await;
    let reported = Reported::default();
    let listener = ends
        .client
        .listen("home", "own", reported.options())
        .await
        .unwrap();
    let (mut here, mut there) = through(&listener, &app).await;

    ends.end_sessions();

    assert_eq!(end_of(&mut here).await, io::ErrorKind::ConnectionReset);
    assert_eq!(end_of(&mut there).await, io::ErrorKind::ConnectionReset);
    assert!(matches!(reported.all(1).await[..], [Error::SessionLost(_)]));
    through(&listener, &app).await;
    assert_eq!(ends.state().asked.len(), 2);
}

#[tokio::test]
async fn a_client_that_nobody_uses_makes_no_call() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let listener = listen(&ends.client, "echo").await;
    let mut stream = ends.client.connect("home", "echo").await.unwrap();
    assert!(answers(&mut stream).await);
    let calls = || {
        let state = ends.state();
        let calls = [&state.asked, &state.further, &state.checked];
        let others = [&state.resumed, &state.terminated];
        calls
            .map(Vec::len)
            .iter()
            .chain(&others.map(Vec::len))
            .sum()
    };
    let before: usize = calls();

    sleep(Duration::from_secs(3)).await;
    drop(stream);
    sleep(Duration::from_secs(3)).await;

    assert_eq!(calls(), before);
    drop(listener);
}

/// The sessions that the broker was asked to end.
fn terminated(ends: &Ends) -> Vec<String> {
    let state = ends.state();
    let sessions = state.terminated.iter();
    sessions
        .map(|asked| asked["session"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn a_session_ends_when_the_last_that_uses_it_is_dropped() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let client = ends.another_client();
    let listener = listen(&client, "echo").await;
    let mut stream = client.connect("home", "echo").await.unwrap();

    drop(client);
    assert!(answers(&mut stream).await);
    drop(stream);
    sleep(Duration::from_millis(500)).await;
    assert_eq!(terminated(&ends), [] as [&str; 0]);

    // The listener is the client's last.
    drop(listener);
    ends.until("ended", |state| !state.terminated.is_empty())
        .await;
    assert_eq!(terminated(&ends), ["session-1"]);
    assert!(ends.state().service_at().is_empty());
}

#[tokio::test]
async fn a_session_is_kept_no_longer_than_an_idle_limit_after_its_last_stream() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let client = ends.another_client().idle_limit(Duration::from_secs(1));
    let mut stream = client.connect("home", "echo").await.unwrap();

    // It is in use, however quiet, and then again.
    sleep(Duration::from_millis(1500)).await;
    assert!(answers(&mut stream).await);
    drop(stream);
    sleep(Duration::from_millis(600)).await;
    drop(client.connect("home", "echo").await.unwrap());
    sleep(Duration::from_millis(600)).await;
    assert_eq!(terminated(&ends), [] as [&str; 0]);

    ends.until("ended", |state| !state.terminated.is_empty())
        .await;
    assert_eq!(terminated(&ends), ["session-1"]);
    // The client starts another when it needs one.
    let mut stream = client.connect("home", "echo").await.unwrap();
    assert!(answers(&mut stream).await);
    assert_eq!(ends.state().asked.len(), 2);
}

/// Whether the echo service answers through a port.
async fn echoes(port: std::net::SocketAddr) -> bool {
    let mut connection = TcpStream::connect(port).await.unwrap();
    let mut answer = [0; 5];
    let answered = async {
        connection.write_all(b"hello").await?;
        connection.read_exact(&mut answer).await
    };
    let answered = timeout(PATIENCE, answered).await;
    answered.expect("it does not answer").is_ok() && &answer == b"hello"
}

/// As a saved listener's (spec #151, decision 32): it holds no session until its first
/// connection, and none after its idle limit, while its port stays open.
#[tokio::test]
async fn a_listeners_session_starts_at_its_first_connection_ends_when_idle_and_starts_again() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let client = ends.another_client().idle_limit(Duration::from_secs(1));
    let listener = client
        .listen("home", "echo", Default::default())
        .await
        .unwrap();
    sleep(Duration::from_millis(300)).await;
    assert!(ends.state().asked.is_empty());

    assert!(echoes(listener.local_addr()).await);
    assert_eq!(ends.state().asked.len(), 1);
    ends.until("ended", |state| !state.terminated.is_empty())
        .await;
    assert_eq!(terminated(&ends), ["session-1"]);

    // The port is still open, and its next connection starts another.
    assert!(echoes(listener.local_addr()).await);
    assert_eq!(ends.state().asked.len(), 2);
}

#[tokio::test]
async fn a_client_with_no_idle_limit_keeps_its_session_after_its_last_stream() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let client = ends.another_client();
    drop(client.connect("home", "echo").await.unwrap());

    sleep(Duration::from_secs(3)).await;

    assert_eq!(terminated(&ends), [] as [&str; 0]);
    let mut stream = client.connect("home", "echo").await.unwrap();
    assert!(answers(&mut stream).await);
    assert_eq!(ends.state().asked.len(), 1);
}

#[tokio::test]
async fn a_client_that_closes_has_ended_its_sessions_and_what_they_carried() {
    let ends = Ends::start().await;
    let app = app_of_ones_own(&ends).await;
    ends.add_app_service("echo").await;
    let reported = Reported::default();
    let options = reported.options();
    let listener = ends.client.listen("home", "own", options).await.unwrap();
    let (mut here, mut there) = through(&listener, &app).await;
    let stream = ends.client.connect("home", "echo").await.unwrap();

    let began = Instant::now();
    ends.client.close().await;

    assert!(began.elapsed() < Duration::from_secs(4));
    assert_eq!(terminated(&ends), ["session-1"]);
    let error = read_to_end(stream).await.unwrap_err();
    assert!(matches!(Error::of(&error), Some(Error::SessionLost(_))));
    assert_eq!(end_of(&mut here).await, io::ErrorKind::ConnectionReset);
    assert_eq!(end_of(&mut there).await, io::ErrorKind::ConnectionReset);
    assert!(matches!(reported.all(1).await[..], [Error::SessionLost(_)]));
    ends.until("free", |state| state.service_at().is_empty())
        .await;

    // For good.
    let error = ends.client.connect("home", "echo").await.unwrap_err();
    assert!(matches!(error, Error::SessionLost(_)), "{error}");
    assert_eq!(ends.state().asked.len(), 1);
    ends.client.close().await;
    assert_eq!(terminated(&ends), ["session-1"]);
}

#[tokio::test]
async fn a_client_that_closes_leaves_a_session_to_the_others_that_have_it() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let [first, second] = ["ann", "ann"].map(|person| ends.client_of(person));
    first.connect("home", "echo").await.unwrap();
    let mut stream = second.connect("home", "echo").await.unwrap();

    first.close().await;

    assert!(answers(&mut stream).await);
    assert_eq!(terminated(&ends), [] as [&str; 0]);
    second.close().await;
    assert_eq!(terminated(&ends), ["session-1"]);
}

/// The client that started a session is closed, and its person signed out of it, while
/// another client of the person's keeps the session: that one calls the broker for it.
#[tokio::test]
async fn a_shared_session_whose_starter_is_gone_is_resumed_and_ended_by_another_client() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let signed_out = Arc::new(AtomicBool::new(false));
    let out = signed_out.clone();
    let first = Client::new(ends.client.broker(), move || {
        std::future::ready(match out.load(Ordering::SeqCst) {
            true => Err(Error::SignInNeeded("signed out".into())),
            false => Ok(AccessToken::new(token("ann", "ann"))),
        })
    });
    let first = first.unwrap();
    first.connect("home", "echo").await.unwrap();
    let second = ends.client_of("ann");
    let mut stream = second.connect("home", "echo").await.unwrap();
    first.close().await;
    drop(first);
    signed_out.store(true, Ordering::SeqCst);

    ends.drop_connections();

    assert!(answers(&mut stream).await);
    assert_eq!(ends.state().resumed, [json!({"session": "session-1"})]);
    assert_eq!(ends.state().asked.len(), 1);
    // The second has no stream of it, and the first is closed: only the second can end it.
    drop(stream);
    second.close().await;
    assert_eq!(terminated(&ends), ["session-1"]);
    ends.until("free", |state| state.service_at().is_empty())
        .await;
}

/// A client of a person's whose token comes to say that it is somebody else's.
fn turning(ends: &Ends, turned: Arc<AtomicBool>) -> Client {
    let client = Client::new(ends.client.broker(), move || {
        let is = if turned.load(Ordering::SeqCst) {
            "bob"
        } else {
            "ann"
        };
        std::future::ready(Ok(AccessToken::new(token("ann", is))))
    });
    client.unwrap()
}

/// What the broker answers for a reason of its own it would answer each client: the
/// session goes on, and the next try is the agent's to time.
#[tokio::test]
async fn a_shared_session_is_not_lost_while_the_broker_cannot_resume_it_for_now() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let turned = Arc::new(AtomicBool::new(false));
    let first = turning(&ends, turned.clone());
    first.connect("home", "echo").await.unwrap();
    let second = ends.client_of("ann");
    let mut stream = second.connect("home", "echo").await.unwrap();
    first.close().await;
    drop(first);
    // The broker does not have the session as the first's.
    turned.store(true, Ordering::SeqCst);

    let unavailable = json!({"error": "unavailable", "message": "why"});
    ends.state().refusals.insert("/resume", (503, unavailable));
    ends.drop_connections();

    assert!(answers(&mut stream).await);
    assert_eq!(ends.state().resumed.len(), 2);
}

/// Only a client whose own sign-in does not hold leaves it to another.
#[tokio::test]
async fn a_shared_session_is_asked_to_end_once_where_the_broker_refuses_for_a_reason_of_its_own() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let [first, second] = ["ann", "ann"].map(|person| ends.client_of(person));
    first.connect("home", "echo").await.unwrap();
    drop(second.connect("home", "echo").await.unwrap());
    first.close().await;

    let unavailable = json!({"error": "unavailable", "message": "why"});
    ends.state()
        .refusals
        .insert("/terminate", (503, unavailable));
    second.close().await;

    assert_eq!(terminated(&ends), ["session-1"]);
}

#[tokio::test]
async fn a_client_that_closes_ends_what_it_is_about_to_have() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.state().unserved = true;
    let client = ends.another_client();
    let connecting = tokio::spawn({
        let client = client.clone();
        async move { client.connect("home", "echo").await }
    });
    ends.until("started", |state| !state.asked.is_empty()).await;

    let began = Instant::now();
    client.close().await;

    assert!(began.elapsed() < Duration::from_secs(4));
    assert_eq!(terminated(&ends), ["session-1"]);
    let error = connecting.await.unwrap().unwrap_err();
    assert!(matches!(error, Error::SessionLost(_)), "{error}");
}

#[tokio::test]
async fn an_agent_whose_client_ends_the_session_closes_its_apps_connections() {
    let ends = Ends::start().await;
    let app = app_of_ones_own(&ends).await;
    let listener = listen(&ends.client, "own").await;
    let (_here, mut there) = through(&listener, &app).await;

    // The client says so itself, whatever the broker does.
    let unavailable = (503, json!({"error": "unavailable", "message": "why"}));
    ends.state().refusals.insert("/terminate", unavailable);
    ends.client.close().await;

    assert_eq!(end_of(&mut there).await, io::ErrorKind::ConnectionReset);
    let ended = |event: &Event| matches!(event, Event::SessionEnded(_));
    let Event::SessionEnded(why) = ends.event("end of the session", ended).await else {
        unreachable!();
    };
    assert_eq!(why, "the session was ended");
    ends.until("free", |state| state.service_at().is_empty())
        .await;
}

#[tokio::test]
async fn an_agent_whose_client_is_away_closes_its_apps_connections_when_aws_ends_the_session() {
    let ends = Ends::start().await;
    let app = app_of_ones_own(&ends).await;
    let listener = listen(&ends.client, "own").await;
    let (_here, mut there) = through(&listener, &app).await;

    ends.hold();
    // While its client is, and may be back, they stay.
    let read = timeout(Duration::from_secs(8), there.read(&mut [0])).await;
    read.unwrap_err();
    ends.end_sessions();

    assert_eq!(end_of(&mut there).await, io::ErrorKind::ConnectionReset);
    let ended = |event: &Event| matches!(event, Event::SessionEnded(_));
    ends.event("end of the session", ended).await;
}

#[tokio::test]
async fn an_agent_ends_a_session_whose_client_it_has_not_heard_from_for_long_enough() {
    let unheard = Duration::from_secs(1);
    let mut settings = settings();
    settings.tunnel.away = unheard;
    let ends = Ends::with(settings).await;
    let app = app_of_ones_own(&ends).await;
    ends.add_app_service("echo").await;
    let listener = listen(&ends.client, "own").await;
    let (_here, mut there) = through(&listener, &app).await;
    let mut stream = ends.client.connect("home", "echo").await.unwrap();

    // A client that is heard keeps it, for longer than that.
    let began = Instant::now();
    while began.elapsed() < unheard * 3 {
        assert!(answers(&mut stream).await);
        sleep(unheard / 4).await;
    }
    assert!(ends.state().events.iter().all(|event| !ended(event)));

    // One that is gone, as a client that was killed is.
    ends.hold();
    let began = Instant::now();
    assert_eq!(end_of(&mut there).await, io::ErrorKind::ConnectionReset);
    assert!(began.elapsed() < unheard * 4, "{:?}", began.elapsed());
    let Event::SessionEnded(why) = ends.event("end of the session", ended).await else {
        unreachable!();
    };
    assert_eq!(why, "its client was not heard from for too long");
    ends.until("free", |state| state.service_at().is_empty())
        .await;
}

fn ended(event: &Event) -> bool {
    matches!(event, Event::SessionEnded(_))
}

#[tokio::test]
async fn a_session_that_was_started_and_did_not_open_is_ended() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    // The agent does not let the client in.
    ends.state().grant_holds = -3600;

    ends.client.connect("home", "echo").await.unwrap_err();

    assert_eq!(terminated(&ends), ["session-1"]);
}

/// How long after the first of them each start was asked for, in whole seconds.
async fn starts(ends: &Ends, connects: usize, connect: impl AsyncFn() -> Error) -> Vec<u64> {
    let mut starts = Vec::new();
    let began = Instant::now();
    for _ in 0..connects {
        let refusal = json!({"error": "tunnel_offline", "message": "why"});
        ends.state().refusals.insert("/sessions", (409, refusal));
        let error = connect().await;
        assert_eq!(error, Error::TunnelOffline("why".into()));
        starts.push(began.elapsed().as_secs());
    }
    starts
}

#[tokio::test]
async fn a_client_waits_twice_as_long_after_each_session_that_it_could_not_start() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;

    let connect = async || ends.client.connect("home", "echo").await.unwrap_err();
    assert_eq!(starts(&ends, 4, connect).await, [0, 1, 3, 7]);

    // Whoever comes meanwhile waits for the same start.
    let (a, b) = tokio::join!(
        ends.client.connect("home", "echo"),
        ends.client.connect("home", "echo"),
    );
    a.unwrap();
    b.unwrap();
    assert_eq!(ends.state().asked.len(), 5);
}

#[tokio::test]
async fn the_clients_of_a_person_wait_together_and_for_one_tunnel() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;

    // Each is made anew, as by a program that makes one for each thing it does.
    let connect = async || {
        let client = ends.client_of("ann");
        client.connect("home", "echo").await.unwrap_err()
    };
    assert_eq!(starts(&ends, 3, connect).await, [0, 1, 3]);

    let began = Instant::now();
    let others = [ends.client_of("ann"), ends.client_of("bob")];
    others[0].connect("desk", "echo").await.unwrap();
    others[1].connect("home", "echo").await.unwrap();
    assert!(began.elapsed() < Duration::from_secs(2));
}

#[tokio::test]
async fn a_client_waits_after_a_session_that_was_short_lived_and_not_to_join_one() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let client = ends.client_of("ann");
    let stream = client.connect("home", "echo").await.unwrap();
    ends.end_sessions();
    read_to_end(stream).await.unwrap_err();

    let began = Instant::now();
    client.connect("home", "echo").await.unwrap();
    assert!(began.elapsed() >= Duration::from_millis(900));

    let began = Instant::now();
    let another = ends.client_of("ann");
    another.connect("home", "echo").await.unwrap();
    assert!(began.elapsed() < Duration::from_millis(900));
    assert_eq!(ends.state().asked.len(), 2);
}
