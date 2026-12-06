//! Plain sessions: what becomes of one that a client with no tunnel layer opens, as AWS's
//! own client does, by whether its device turned plain access on.

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    time::{Instant, sleep, timeout},
};
use zae_tunnel_agent::{Event, Settings};
use zae_tunnel_client::{Error, Refusal};
use zae_tunnel_core::session::{
    Frame, Received, Role,
    plain::{Event as PlainEvent, Input, Output, PlainSession, StreamId},
};
use zae_tunnel_native::{Incoming, WebSocket, driver, plain};

use crate::{
    Configuration, assert_closed_without_a_reason,
    ends::{Ends, payload, settings},
    impatient, is_at, read_to_end,
};

/// How long what is to happen may take.
const PATIENCE: Duration = Duration::from_secs(20);

/// The version that AWS's client of now reports.
const CLIENT: &str = "1.2.896.0";

/// The properties that a deployment's own session document has.
const OURS: [(&str, &str); 2] = [("type", "LocalPortForwarding"), ("portNumber", "1")];

/// A client with no tunnel layer.
struct Plain {
    session: PlainSession<fn(&mut [u8])>,
    /// Its id, by which it connects again.
    id: String,
    socket: WebSocket,
    open: bool,
    had: HashMap<StreamId, Vec<u8>>,
    closed: HashSet<StreamId>,
    /// Nothing is at the other end any more.
    gone: bool,
}

impl Plain {
    /// A session that a holder of the account's own credentials started, whose document
    /// has these properties.
    async fn start(ends: &Ends, properties: &[(&str, &str)]) -> Plain {
        let version = CLIENT.into();
        let random: fn(&mut [u8]) = driver::random;
        let role = Role::Client { version };
        let mut session = PlainSession::new(role, Default::default(), random);
        let (id, socket) = ends.named_session_with(properties).await;
        session.handle(driver::now(), Input::Connected { token: "a-token" });
        Plain {
            session,
            id,
            socket,
            open: false,
            had: HashMap::new(),
            closed: HashSet::new(),
            gone: false,
        }
    }

    /// Goes on until something is so.
    async fn until<T>(&mut self, what: &str, so: impl FnMut(&Plain) -> Option<T>) -> T {
        let so = timeout(PATIENCE, self.go_on(so)).await;
        so.unwrap_or_else(|_| panic!("{what} is not so"))
    }

    /// Goes on for as long as this takes.
    async fn during<T>(&mut self, what: impl Future<Output = T>) -> T {
        tokio::select! {
            done = timeout(PATIENCE, what) => done.expect("it takes too long"),
            () = self.go_on(|_| None) => unreachable!(),
        }
    }

    async fn go_on<T>(&mut self, mut so: impl FnMut(&Plain) -> Option<T>) -> T {
        loop {
            loop {
                match self.session.poll(driver::now()) {
                    Output::Send(frame) => {
                        // It shows when it is read from.
                        let _ = self.socket.send(frame).await;
                    }
                    Output::Event(event) => self.take(event),
                    Output::Wait(_) => break,
                }
            }
            if let Some(so) = so(self) {
                return so;
            }
            if self.gone {
                return std::future::pending().await;
            }
            match timeout(Duration::from_millis(50), self.socket.next()).await {
                Ok(Incoming::Message(message)) => {
                    self.session.handle(driver::now(), Input::Message(message));
                }
                Ok(Incoming::Closed) => self.gone = true,
                Ok(Incoming::Alive) | Err(_) => {}
            }
        }
    }

    fn take(&mut self, event: PlainEvent) {
        match event {
            PlainEvent::Open { .. } => self.open = true,
            PlainEvent::Bytes { stream, bytes } => {
                self.had
                    .entry(stream)
                    .or_default()
                    .extend_from_slice(&bytes);
            }
            PlainEvent::Closed(stream) => {
                self.closed.insert(stream);
            }
            PlainEvent::Ended(_) => self.gone = true,
            PlainEvent::Opened(_) | PlainEvent::Writable(_) | PlainEvent::Reconnect => {}
        }
    }

    /// Its connection is lost, as one that AWS relays is where a device's network carries
    /// nothing for a while, and it has another to the same session.
    async fn reconnect(&mut self, ends: &Ends) {
        ends.drop_connections();
        self.gone().await;
        self.session.handle(driver::now(), Input::Disconnected);
        self.socket = ends.connect_to(&self.id).await;
        self.gone = false;
        self.session
            .handle(driver::now(), Input::Connected { token: "a-token" });
    }

    /// A connection of an app's to it.
    async fn connect(&mut self) -> StreamId {
        self.until("the session is open", |it| it.open.then_some(()))
            .await;
        self.session.open(driver::now()).expect("there is room")
    }

    fn write(&mut self, stream: StreamId, bytes: &[u8]) -> usize {
        let input = Input::Write { stream, bytes };
        self.session.handle(driver::now(), input)
    }

    fn close(&mut self, stream: StreamId) {
        self.session.handle(driver::now(), Input::Close(stream));
    }

    /// What came in on a stream, once it is as much.
    async fn read(&mut self, stream: StreamId, length: usize) -> Vec<u8> {
        self.until("that much came in", |it| {
            let had = it.had.get(&stream)?;
            (had.len() >= length).then(|| had.clone())
        })
        .await
    }

    async fn closed(&mut self, stream: StreamId) {
        self.until("the stream is closed", |it| {
            it.closed.contains(&stream).then_some(())
        })
        .await;
    }

    async fn gone(&mut self) {
        self.until("the session is gone", |it| it.gone.then_some(()))
            .await;
    }

    /// Nothing that it says leads anywhere, and it is let go.
    async fn finds_it_closed(mut self) {
        // The handshake is AWS's, which tells nobody of what the device lets in.
        let stream = self.connect().await;
        self.write(stream, b"hello");
        self.gone().await;
        assert_eq!(self.had.get(&stream), None);
    }

    async fn echoes(&mut self) {
        let stream = self.connect().await;
        self.write(stream, b"hello");
        assert_eq!(self.read(stream, 5).await, b"hello");
    }
}

#[tokio::test]
async fn a_plain_session_reaches_the_service_that_the_device_turned_plain_access_on_for() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.plain_access("echo", true);

    let mut plain = Plain::start(&ends, &OURS).await;

    plain.echoes().await;
    let open = Event::PlainSessionOpen("echo".into());
    ends.event("open session", |event| *event == open).await;
}

/// What the device's agent does soon.
fn attentive() -> Settings {
    Settings {
        look: Duration::from_millis(50),
        ..impatient()
    }
}

/// The document's properties that name a port of the device, as AWS's own document has them.
fn port(port: &str) -> [(&str, &str); 2] {
    [("type", "LocalPortForwarding"), ("portNumber", port)]
}

/// A service to an app of the test's own.
async fn app_service(ends: &Ends, name: &str) -> (TcpListener, String) {
    let app = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = app.local_addr().unwrap();
    ends.add_service(name, &address.to_string());
    (app, address.port().to_string())
}

async fn refusal(ends: &Ends) -> String {
    let refused = |event: &Event| matches!(event, Event::SessionRefused(_));
    match ends.event("refusal", refused).await {
        Event::SessionRefused(why) => why,
        event => unreachable!("{event:?}"),
    }
}

/// Nobody has connected to it.
async fn assert_unreached(app: &TcpListener) {
    let reached = timeout(Duration::from_millis(50), app.accept()).await;
    assert!(reached.is_err(), "{reached:?}");
}

#[tokio::test]
async fn a_plain_session_is_closed_without_a_reason_while_plain_access_is_off() {
    let ends = Ends::with(impatient()).await;
    let (app, its_port) = app_service(&ends, "echo").await;

    for properties in [OURS, port(&its_port)] {
        ends.state().events.clear();
        Plain::start(&ends, &properties)
            .await
            .finds_it_closed()
            .await;

        assert_eq!(refusal(&ends).await, "the channel took too long to open");
        assert_closed_without_a_reason(&ends);
    }
    assert_unreached(&app).await;
    assert!(
        !ends
            .state()
            .events
            .iter()
            .any(|it| matches!(it, Event::PlainSessionOpen(_))),
    );
}

#[tokio::test]
async fn plain_access_for_one_service_opens_no_other() {
    let ends = Ends::with(impatient()).await;
    ends.add_app_service("echo").await;
    let (other, others_port) = app_service(&ends, "other").await;
    let unlisted = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let no_services_port = unlisted.local_addr().unwrap().port().to_string();
    ends.plain_access("echo", true);

    for its_port in [others_port, no_services_port] {
        let there = ("host", "127.0.0.1");
        let [kind, number] = port(&its_port);
        for properties in [vec![kind, number], vec![kind, number, there]] {
            Plain::start(&ends, &properties)
                .await
                .finds_it_closed()
                .await;
        }
    }

    assert_unreached(&other).await;
    assert_unreached(&unlisted).await;
    // The one that has it is reached by either name.
    let echo = ends.app.echo.port().to_string();
    for properties in [OURS, port(&echo)] {
        Plain::start(&ends, &properties).await.echoes().await;
    }
}

#[tokio::test]
async fn a_session_that_names_none_of_several_services_leads_to_none() {
    let ends = Ends::with(impatient()).await;
    ends.add_app_service("echo").await;
    let (other, _) = app_service(&ends, "other").await;
    ends.plain_access("echo", true);
    ends.plain_access("other", true);

    Plain::start(&ends, &OURS).await.finds_it_closed().await;

    assert_unreached(&other).await;
    let echo = ends.app.echo.port().to_string();
    let mut plain = Plain::start(&ends, &port(&echo)).await;
    plain.echoes().await;
    assert_unreached(&other).await;
}

#[tokio::test]
async fn a_client_of_the_owners_goes_on_as_before_where_plain_access_is_on() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.add_app_service("http").await;
    ends.plain_access("echo", true);
    ends.documents_say(&OURS);
    let sent = payload(100_000);

    let stream = ends.client.connect("home", "echo").await.unwrap();
    let (mut receiver, mut sender) = tokio::io::split(stream);
    let mut answer = vec![0; sent.len()];
    let (written, read) = tokio::join!(sender.write_all(&sent), receiver.read_exact(&mut answer));
    written.unwrap();
    read.unwrap();

    assert!(answer == sent);
    let crossed = ends.crossed();
    assert!(crossed.bytes() > 2 * sent.len());
    for part in sent.chunks(16).step_by(100) {
        assert!(!crossed.has(part));
    }
    // It has services that have no plain access, and those that its grants are for alone.
    ends.client.connect("home", "http").await.unwrap();
    ends.state().grants = Some("http".into());
    let client = ends.another_client();
    let stream = client.connect("home", "echo").await.unwrap();
    let error = read_to_end(stream).await.unwrap_err();
    let named = Error::of(&error).unwrap();
    assert_eq!(named, &Error::Refused(Refusal::ServiceNotAllowed));
    // Nor is one let in with a grant that is none.
    ends.state().grants = None;
    ends.state().signs_with = 2;
    let error = ends.another_client().connect("home", "echo").await;
    assert!(matches!(error, Err(Error::SessionLost(_))), "{error:?}");
    let plain = |event: &Event| matches!(event, Event::PlainSessionOpen(_));
    assert!(!ends.state().events.iter().any(plain));
}

#[tokio::test]
async fn to_turn_plain_access_off_ends_what_it_let_in() {
    let ends = Ends::with(attentive()).await;
    let (app, its_port) = app_service(&ends, "echo").await;
    ends.plain_access("echo", true);
    let mut plain = Plain::start(&ends, &port(&its_port)).await;
    let stream = plain.connect().await;
    plain.write(stream, b"hello");
    let mut connection = plain.during(app.accept()).await.unwrap().0;
    let mut had = [0; 5];
    plain.during(connection.read_exact(&mut had)).await.unwrap();
    // One whose client has said nothing.
    let mut silent = Plain::start(&ends, &port(&its_port)).await;
    silent.until("it is open", |it| it.open.then_some(())).await;

    ends.plain_access("echo", false);

    plain.gone().await;
    let end = connection.read(&mut had).await.unwrap_err();
    assert_eq!(end.kind(), std::io::ErrorKind::ConnectionReset);
    let why = "its service has no plain access any more";
    let ended = Event::SessionEnded(why.into());
    ends.event("end", |event| *event == ended).await;
    silent.gone().await;
    assert_eq!(refusal(&ends).await, "the channel took too long to open");
    assert_unreached(&app).await;
}

#[tokio::test]
async fn a_stream_of_a_session_whose_service_lost_plain_access_leads_nowhere() {
    // It looks too late.
    let ends = Ends::with(Settings {
        look: Duration::from_secs(3600),
        ..impatient()
    })
    .await;
    let (app, its_port) = app_service(&ends, "echo").await;
    ends.plain_access("echo", true);
    let mut plain = Plain::start(&ends, &port(&its_port)).await;
    let stream = plain.connect().await;
    plain.write(stream, b"hello");
    plain.during(app.accept()).await.unwrap();

    ends.unmaps("echo");
    let (other, _) = app_service(&ends, "echo").await;
    let stream = plain.connect().await;
    plain.write(stream, b"hello");

    plain.gone().await;
    assert_unreached(&app).await;
    assert_unreached(&other).await;
}

#[tokio::test]
async fn a_client_that_is_silent_for_long_is_let_in_once_it_speaks() {
    let ends = Ends::with(impatient()).await;
    ends.add_app_service("echo").await;
    ends.plain_access("echo", true);
    let mut plain = Plain::start(&ends, &OURS).await;

    let handshake = impatient().tunnel.handshake_timeout;
    plain.during(sleep(4 * handshake)).await;

    plain.echoes().await;
}

#[tokio::test]
async fn each_connection_of_a_plain_session_is_its_own() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.plain_access("echo", true);
    let mut plain = Plain::start(&ends, &OURS).await;
    let sent = payload(60_000);

    let mut streams = Vec::new();
    for at in 0..20 {
        let stream = plain.connect().await;
        let part = sent[at * 1000..].to_vec();
        assert_eq!(plain.write(stream, &part), part.len());
        streams.push((stream, part));
    }

    for (stream, part) in streams {
        assert!(plain.read(stream, part.len()).await == part);
        plain.close(stream);
    }
    plain.echoes().await;
}

#[tokio::test]
async fn an_app_has_what_the_client_sent_before_it_closed_its_connection() {
    let ends = Ends::start().await;
    let (app, its_port) = app_service(&ends, "echo").await;
    ends.plain_access("echo", true);
    let mut plain = Plain::start(&ends, &port(&its_port)).await;
    let sent = payload(60_000);
    let stream = plain.connect().await;
    assert_eq!(plain.write(stream, &sent), sent.len());
    plain.close(stream);

    let mut connection = plain.during(app.accept()).await.unwrap().0;
    let mut had = Vec::new();
    plain
        .during(connection.read_to_end(&mut had))
        .await
        .unwrap();

    assert!(had == sent);
    // What the app says to nobody is no error of its, and its connection is not reset.
    connection.write_all(&sent).await.unwrap();
    plain.during(sleep(Duration::from_millis(200))).await;
    connection.write_all(&sent).await.unwrap();
    connection.shutdown().await.unwrap();
    let end = plain.during(connection.read(&mut [0])).await;
    assert_eq!(end.unwrap(), 0);
}

#[tokio::test]
async fn a_client_has_what_the_app_sent_before_it_closed_its_connection() {
    let ends = Ends::start().await;
    let (app, its_port) = app_service(&ends, "echo").await;
    ends.plain_access("echo", true);
    let mut plain = Plain::start(&ends, &port(&its_port)).await;
    let sent = payload(300_000);
    let stream = plain.connect().await;

    let mut connection = plain.during(app.accept()).await.unwrap().0;
    plain.during(connection.write_all(&sent)).await.unwrap();
    connection.shutdown().await.unwrap();

    plain.closed(stream).await;
    assert!(plain.had[&stream] == sent);
    let end = plain.during(connection.read(&mut [0])).await;
    assert_eq!(end.unwrap(), 0);
    plain.connect().await;
    plain.during(app.accept()).await.unwrap();
}

#[tokio::test]
async fn an_app_that_is_not_there_closes_its_connection_and_not_the_session() {
    let ends = Ends::start().await;
    let (app, its_port) = app_service(&ends, "echo").await;
    ends.plain_access("echo", true);
    drop(app);
    let mut plain = Plain::start(&ends, &port(&its_port)).await;
    let stream = plain.connect().await;

    plain.closed(stream).await;

    let app = TcpListener::bind(format!("127.0.0.1:{its_port}")).await;
    let app = app.unwrap();
    plain.connect().await;
    plain.during(app.accept()).await.unwrap();
}

#[tokio::test]
async fn an_app_whose_plain_session_is_gone_does_not_take_what_it_has_for_all() {
    let ends = Ends::start().await;
    let (app, its_port) = app_service(&ends, "echo").await;
    ends.plain_access("echo", true);
    let mut plain = Plain::start(&ends, &port(&its_port)).await;
    let stream = plain.connect().await;
    plain.write(stream, b"hello");
    let mut connection = plain.during(app.accept()).await.unwrap().0;
    let mut had = [0; 5];
    plain.during(connection.read_exact(&mut had)).await.unwrap();

    // A client that lost its channel may connect again, until AWS ends the session.
    drop(plain);
    ends.end_sessions();

    let read = timeout(PATIENCE, connection.read(&mut had)).await;
    let end = read.unwrap().unwrap_err();
    assert_eq!(end.kind(), std::io::ErrorKind::ConnectionReset);
}

#[tokio::test]
async fn an_app_that_does_not_read_holds_back_the_client_of_a_plain_session() {
    let ends = Ends::start().await;
    let (app, its_port) = app_service(&ends, "echo").await;
    ends.plain_access("echo", true);
    let mut plain = Plain::start(&ends, &port(&its_port)).await;
    let stream = plain.connect().await;
    let mut connection = plain.during(app.accept()).await.unwrap().0;
    let chunk = payload(16 * 1024);

    let mut written = 0;
    let mut quiet = 0;
    while quiet < 20 {
        match plain.write(stream, &chunk) {
            0 => {
                quiet += 1;
                plain.during(sleep(Duration::from_millis(50))).await;
            }
            count => {
                quiet = 0;
                written += count;
            }
        }
        // As much as each end holds, and the system for the connection.
        assert!(written < 64 << 20, "nothing holds it back");
    }
    plain.close(stream);

    let mut had = Vec::new();
    plain
        .during(connection.read_to_end(&mut had))
        .await
        .unwrap();
    assert_eq!(had.len(), written);
}

#[tokio::test]
async fn a_device_sends_a_plain_session_at_the_cap_of_its_configuration() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("agent.json");
    std::fs::write(&file, r#"{"rate_cap": 200000}"#).unwrap();
    let configuration = Configuration::new(file.clone());
    configuration.look();
    let ends = Ends::with(Settings {
        configuration: configuration.clone(),
        ..settings()
    })
    .await;
    ends.add_app_service("source").await;
    ends.plain_access("source", true);
    let mut plain = Plain::start(&ends, &OURS).await;

    let began = Instant::now();
    let stream = plain.connect().await;
    plain.write(stream, b"300000\n");
    plain.read(stream, 300_000).await;
    is_at(200_000, 300_000, began.elapsed());

    std::fs::remove_file(&file).unwrap();
    configuration.look();
    let began = Instant::now();
    let stream = plain.connect().await;
    plain.write(stream, b"600000\n");
    plain.read(stream, 600_000).await;
    let took = began.elapsed();
    assert!(took < Duration::from_secs(1), "{took:?}");
}

/// Our own client, in a plain session, as the pairings with AWS's agent use it: the
/// native driver in the client's role, whose streams are read and written as connections.
#[tokio::test]
async fn our_client_carries_connections_in_a_plain_session_with_the_native_driver() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.plain_access("echo", true);
    let mut socket = ends.session_with(&OURS).await;
    let mut driver = plain::Driver::client(CLIENT.into(), Default::default());
    driver.handle(Input::Connected { token: "a-token" });
    assert!(driver.open().is_none(), "a stream before the handshake");

    let opened = timeout(PATIENCE, driver.next(Some(&mut socket))).await;
    assert!(matches!(opened, Ok(plain::Happened::Open)), "{opened:?}");
    let sent = [payload(100_000), payload(3)];
    let [big, small] = sent.each_ref().map(|_| driver.open().expect("it is open"));
    let echo = async |stream: plain::Stream, sent: &[u8]| {
        let (mut receiver, mut sender) = (&stream, &stream);
        let mut answer = vec![0; sent.len()];
        let (written, read) =
            tokio::join!(sender.write_all(sent), receiver.read_exact(&mut answer));
        written.unwrap();
        read.unwrap();
        answer
    };
    let carried = async {
        loop {
            let happened = driver.next(Some(&mut socket)).await;
            assert!(
                !matches!(happened, plain::Happened::Ended(_)),
                "{happened:?}"
            );
        }
    };
    // At once, over the one session.
    let both = async { tokio::join!(echo(big, &sent[0]), echo(small, &sent[1])) };
    let answers = tokio::select! {
        answers = timeout(PATIENCE, both) => answers.unwrap(),
        () = carried => unreachable!(),
    };

    assert!([answers.0, answers.1] == sent);
}

#[tokio::test]
async fn a_plain_session_goes_on_over_another_channel_when_its_channel_is_lost() {
    let ends = Ends::start().await;
    let (app, its_port) = app_service(&ends, "echo").await;
    ends.plain_access("echo", true);
    let mut plain = Plain::start(&ends, &port(&its_port)).await;
    let stream = plain.connect().await;
    plain.write(stream, b"hello");
    let mut connection = plain.during(app.accept()).await.unwrap().0;
    let mut had = [0; 5];
    plain.during(connection.read_exact(&mut had)).await.unwrap();

    plain.reconnect(&ends).await;

    // The app's connection is the one it was, and carries what was sent since, both ways.
    plain.write(stream, b"again");
    plain.during(connection.read_exact(&mut had)).await.unwrap();
    assert_eq!(&had, b"again");
    plain.during(connection.write_all(b"back")).await.unwrap();
    assert_eq!(plain.read(stream, 4).await, b"back");
    let ended = |event: &Event| matches!(event, Event::SessionEnded(_));
    assert!(
        !ends.state().events.iter().any(ended),
        "{:?}",
        ends.state().events
    );
}

/// What the device's agent takes to be gone soon: a client not heard from for so long.
fn unheard_for(unheard: Duration) -> Settings {
    let mut settings = settings();
    settings.tunnel.away = unheard;
    settings
}

/// The last that the agent sent tells AWS that the session ended.
fn assert_aws_told(ends: &Ends) {
    let crossed = ends.crossed();
    let messages = crossed.messages(false).into_iter();
    let last = messages.filter_map(Received::decode).last().unwrap();
    let last: serde_json::Value = serde_json::from_slice(&last.payload).unwrap();
    assert_eq!(last["SessionState"], "Terminating");
}

const UNHEARD: &str = "its client was not heard from for too long";

#[tokio::test]
async fn an_agent_ends_a_plain_session_whose_client_it_has_not_heard_from_for_long_enough() {
    let unheard = Duration::from_secs(1);
    let ends = Ends::with(unheard_for(unheard)).await;
    let (app, its_port) = app_service(&ends, "echo").await;
    ends.plain_access("echo", true);
    let mut plain = Plain::start(&ends, &port(&its_port)).await;
    let stream = plain.connect().await;
    plain.write(stream, b"hello");
    let mut connection = plain.during(app.accept()).await.unwrap().0;
    let mut had = [0; 5];
    plain.during(connection.read_exact(&mut had)).await.unwrap();

    // A client that is heard keeps it, for longer than that.
    let began = Instant::now();
    while began.elapsed() < unheard * 3 {
        plain.write(stream, b"again");
        plain.during(connection.read_exact(&mut had)).await.unwrap();
        plain.during(sleep(unheard / 4)).await;
    }
    let ended = |event: &Event| matches!(event, Event::SessionEnded(_));
    assert!(!ends.state().events.iter().any(ended));

    // One that says nothing, as AWS's client that died or that carries nothing does.
    let began = Instant::now();
    let end = timeout(PATIENCE, connection.read(&mut had)).await;
    assert_eq!(
        end.unwrap().unwrap_err().kind(),
        std::io::ErrorKind::ConnectionReset
    );
    assert!(began.elapsed() < unheard * 4, "{:?}", began.elapsed());
    let Event::SessionEnded(why) = ends.event("end of the session", ended).await else {
        unreachable!();
    };
    assert_eq!(why, UNHEARD);
    ends.until("free", |state| state.service_at().is_empty())
        .await;
    assert_aws_told(&ends);
    drop(plain);
}

#[tokio::test]
async fn an_agent_that_ends_a_plain_session_while_its_channel_is_lost_tells_aws_on_another() {
    let ends = Ends::with(unheard_for(Duration::from_secs(1))).await;
    let plain = ended_while_its_channel_is_lost(&ends).await;

    // It comes back while the agent still asks for another channel.
    let _aws = ends.connect_to(&plain.id).await;
    assert_aws_told_on_another(&ends).await;
}

#[tokio::test]
async fn an_agent_that_ends_a_plain_session_asks_again_where_the_channel_it_was_opening_fails() {
    let ends = Ends::with(unheard_for(Duration::from_secs(1))).await;
    let plain = ended_while_its_channel_is_lost(&ends).await;

    ends.state().channels_fail = 1;
    let _failed = ends.connect_to(&plain.id).await;
    let _aws = ends.connect_to(&plain.id).await;
    assert_aws_told_on_another(&ends).await;
}

#[tokio::test]
async fn an_agent_that_ends_a_plain_session_asks_again_where_the_channel_it_opened_is_lost() {
    let ends = Ends::with(unheard_for(Duration::from_secs(1))).await;
    let plain = ended_while_its_channel_is_lost(&ends).await;

    ends.state().channels_lost = 1;
    let _lost = ends.connect_to(&plain.id).await;
    let _aws = ends.connect_to(&plain.id).await;
    assert_aws_told_on_another(&ends).await;
}

/// A plain session whose device's network drops, and stays down for longer than its client
/// may be away, so that the agent ends it while it has no channel for it.
async fn ended_while_its_channel_is_lost(ends: &Ends) -> Plain {
    let (app, its_port) = app_service(ends, "echo").await;
    ends.plain_access("echo", true);
    let mut plain = Plain::start(ends, &port(&its_port)).await;
    let stream = plain.connect().await;
    plain.write(stream, b"hello");
    let mut connection = plain.during(app.accept()).await.unwrap().0;
    let mut had = [0; 5];
    plain.during(connection.read_exact(&mut had)).await.unwrap();

    ends.drop_connections();
    plain.gone().await;
    let ended = |event: &Event| matches!(event, Event::SessionEnded(_));
    let Event::SessionEnded(why) = ends.event("end of the session", ended).await else {
        unreachable!();
    };
    assert_eq!(why, UNHEARD);
    plain
}

/// The agent opened another channel as it opens any further one, with the client id that
/// it has had all along, and said there that the session ended.
async fn assert_aws_told_on_another(ends: &Ends) {
    ends.until("free", |state| state.service_at().is_empty())
        .await;
    let opens = opens_sent(ends);
    let (first, last) = (&opens[0], &opens[opens.len() - 1]);
    assert!(opens.len() >= 2, "{opens:?}");
    assert_eq!(last["TokenValue"], "the-agents-token");
    assert_eq!(last["ClientId"], first["ClientId"]);
    assert_aws_told(ends);
}

/// The open messages that the agent sent, one for each channel, in order.
fn opens_sent(ends: &Ends) -> Vec<serde_json::Value> {
    let crossed = ends.crossed();
    let texts = crossed
        .0
        .iter()
        .filter_map(|(by_client, frame)| match frame {
            Frame::Text(text) if !by_client => serde_json::from_str(text).ok(),
            _ => None,
        });
    texts
        .filter(|open: &serde_json::Value| open.get("TokenValue").is_some())
        .collect()
}

#[tokio::test]
async fn an_agent_ends_a_session_to_a_service_with_plain_access_whose_client_never_spoke() {
    let unheard = Duration::from_secs(1);
    let ends = Ends::with(unheard_for(unheard)).await;
    ends.add_app_service("echo").await;
    ends.plain_access("echo", true);
    let mut plain = Plain::start(&ends, &OURS).await;
    plain.until("it is open", |it| it.open.then_some(())).await;

    assert_eq!(refusal(&ends).await, UNHEARD);
    ends.until("free", |state| state.service_at().is_empty())
        .await;
    assert_aws_told(&ends);
}
