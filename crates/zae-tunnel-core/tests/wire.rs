//! What a core sends, byte for byte: the fixtures in `aws` are what AWS's own
//! agent and client sent each other (`aws/README.md`).

use std::collections::{BTreeMap, VecDeque};

use bytes::Bytes;
use zae_tunnel_core::{
    UnixMillis,
    session::{Error, Event, Frame, Input, Output, Role, Session, Settings},
};

const PORT: &str = include_str!("aws/port.txt");
const ESCAPED: &str = include_str!("aws/escaped.txt");
const UNKNOWN: &str = include_str!("aws/unknown.txt");
const SPLIT: &str = include_str!("aws/split.txt");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum End {
    Client,
    Agent,
}

/// What one end sent.
#[derive(Clone, Debug)]
struct Sent {
    by: End,
    frame: Frame,
}

impl Sent {
    fn binary(&self) -> Option<&Bytes> {
        match &self.frame {
            Frame::Binary(bytes) => Some(bytes),
            Frame::Text(_) => None,
        }
    }

    /// The date of a message (offset 40), where there is one.
    fn date(&self) -> Option<UnixMillis> {
        let bytes = self.binary()?;
        UnixMillis::new(u64::from_be_bytes(bytes[40..48].try_into().unwrap()))
    }

    /// What a message carries of the app's: its payload type, at offset 112, is 1.
    fn app_bytes(&self) -> Option<&[u8]> {
        let bytes = self.binary()?;
        (bytes[112..116] == [0, 0, 0, 1]).then_some(&bytes[120..])
    }
}

fn exchange(fixture: &str) -> Vec<Sent> {
    let sent = |line: &str| {
        let (end, line) = line.split_once(' ').unwrap();
        let (kind, content) = line.split_once(' ').unwrap();
        Sent {
            by: match end {
                "client" => End::Client,
                _ => End::Agent,
            },
            frame: match kind {
                "text" => Frame::Text(content.into()),
                _ => Frame::Binary(hex(content).into()),
            },
        }
    };
    fixture.lines().map(sent).collect()
}

fn hex(digits: &str) -> Vec<u8> {
    let byte = |at| u8::from_str_radix(&digits[at..at + 2], 16).unwrap();
    (0..digits.len()).step_by(2).map(byte).collect()
}

/// The id a text frame gives under a name.
fn id(text: &str, name: &str) -> Vec<u8> {
    let start = text.find(&format!("\"{name}\":\"")).unwrap() + name.len() + 4;
    hex(&text[start..start + 36].replace('-', ""))
}

/// A core at one end of an exchange, whose randomness is the ids that AWS's end
/// drew, so that all it sends can be compared.
fn core(by: End, role: Role, exchange: &[Sent]) -> Session<impl FnMut(&mut [u8]) + use<>> {
    let mut ids = VecDeque::new();
    for sent in exchange.iter().filter(|sent| sent.by == by) {
        match &sent.frame {
            Frame::Text(text) => ids.extend([id(text, "ClientId"), id(text, "RequestId")]),
            // A message's id is at offset 64, its two halves swapped.
            Frame::Binary(bytes) => ids.push_back([&bytes[72..80], &bytes[64..72]].concat()),
        }
    }
    let random = move |bytes: &mut [u8]| bytes.copy_from_slice(&ids.pop_front().unwrap());
    Session::new(role, Settings::default(), random)
}

fn agent_role() -> Role {
    let properties = [
        ("portNumber", "9101"),
        ("localPortNumber", "0"),
        ("type", "LocalPortForwarding"),
    ];
    Role::Agent {
        version: "3.3.0.0".into(),
        instance_id: "mi-0123".into(),
        session_id: "session-0123".into(),
        properties: BTreeMap::from(properties.map(|(name, value)| (name.into(), value.into()))),
    }
}

fn agent(exchange: &[Sent]) -> Session<impl FnMut(&mut [u8]) + use<>> {
    core(End::Agent, agent_role(), exchange)
}

fn client_role() -> Role {
    let version = "1.3.0.0".into();
    Role::Client { version }
}

fn client(exchange: &[Sent]) -> Session<impl FnMut(&mut [u8]) + use<>> {
    core(End::Client, client_role(), exchange)
}

/// Runs a core at one end of an exchange: it is given what AWS's other end sent,
/// and has to send what AWS's own end sent, byte for byte. Gives its events.
fn run(core: &mut Session<impl FnMut(&mut [u8])>, by: End, exchange: &[Sent]) -> Vec<Event> {
    let mut events = Vec::new();
    let mut rest = exchange;
    let mut now = None;
    while let [sent, after @ ..] = rest {
        // AWS's end made its next message at this time.
        let own = rest.iter().filter(|sent| sent.by == by);
        now = own.clone().find_map(Sent::date).or(now);
        let now = now.unwrap();
        if sent.by != by {
            if let Some(message) = sent.binary() {
                core.handle(now, Input::Message(message.clone()));
            }
            rest = after;
            continue;
        }
        if let Frame::Text(text) = &sent.frame {
            let token = text.split('"').nth(11).unwrap();
            core.handle(now, Input::Connected { token });
        }
        if let Some(bytes) = sent.app_bytes() {
            assert_eq!(core.handle(now, Input::Write(bytes)), bytes.len());
        }
        loop {
            match core.poll(now) {
                Output::Event(event) => events.push(event),
                Output::Send(frame) => break assert_eq!(frame, sent.frame),
                Output::Wait(_) => panic!("it does not send {:?}", sent.frame),
            }
        }
        rest = after;
    }
    events.extend(drain(core, now.unwrap()));
    events
}

/// The events of a core that has nothing to send.
fn drain(core: &mut Session<impl FnMut(&mut [u8])>, now: UnixMillis) -> Vec<Event> {
    let mut events = Vec::new();
    loop {
        match core.poll(now) {
            Output::Event(event) => events.push(event),
            Output::Send(frame) => panic!("it sends {frame:?}"),
            Output::Wait(_) => return events,
        }
    }
}

#[test]
fn the_agent_opens_a_session_as_awss_agent_does() {
    let exchange = exchange(PORT);
    let mut agent = agent(&exchange);

    let events = run(&mut agent, End::Agent, &exchange[..4]);

    assert_eq!(events, []);
}

#[test]
fn the_client_answers_awss_agent_as_awss_client_does() {
    let exchange = exchange(PORT);
    let mut client = client(&exchange);

    let events = run(&mut client, End::Client, &exchange[..9]);

    let peer_version = "3.3.0.0".into();
    assert_eq!(events, [Event::Open { peer_version }]);
}

#[test]
fn the_agent_answers_awss_client_as_awss_agent_does() {
    let exchange = exchange(PORT);
    let mut agent = agent(&exchange);

    let events = run(&mut agent, End::Agent, &exchange[..9]);

    let peer_version = "1.3.0.0".into();
    assert_eq!(events, [Event::Open { peer_version }]);
}

#[test]
fn bytes_travel_between_the_agent_and_awss_client() {
    let exchange = exchange(PORT);
    let mut agent = agent(&exchange);

    let events = run(&mut agent, End::Agent, &exchange);

    let wrote = [Bytes::from("from the client"), Bytes::from("and more")];
    assert_eq!(events[1..], wrote.map(Event::Bytes));
}

#[test]
fn bytes_travel_between_the_client_and_awss_agent() {
    let exchange = exchange(PORT);
    let mut client = client(&exchange);

    let events = run(&mut client, End::Client, &exchange);

    assert_eq!(events[1..], [Event::Bytes("from the app".into())]);
}

/// The payloads that an end sent of one type.
fn payloads(frames: impl IntoIterator<Item = Frame>, payload_type: u8) -> Vec<Bytes> {
    let payload = |frame| match frame {
        Frame::Binary(bytes) if bytes[112..116] == [0, 0, 0, payload_type] => {
            Some(bytes.slice(120..))
        }
        _ => None,
    };
    frames.into_iter().filter_map(payload).collect()
}

fn frames(exchange: &[Sent], by: End) -> Vec<Frame> {
    let sent = exchange.iter().filter(|sent| sent.by == by);
    sent.map(|sent| sent.frame.clone()).collect()
}

/// Gives a core the messages of AWS's other end, and takes what comes out.
fn answer(role: Role, messages: &[Frame]) -> (Vec<Frame>, Vec<Event>) {
    let mut count = 0;
    let random = move |bytes: &mut [u8]| {
        count += 1;
        bytes.fill(count);
    };
    let mut core = Session::new(role, Settings::default(), random);
    let now = UnixMillis::new(1_764_633_600_000).unwrap();
    core.handle(now, Input::Connected { token: "token" });
    for message in messages {
        if let Frame::Binary(message) = message {
            core.handle(now, Input::Message(message.clone()));
        }
    }
    let (mut frames, mut events) = (Vec::new(), Vec::new());
    loop {
        match core.poll(now) {
            Output::Send(frame) => frames.push(frame),
            Output::Event(event) => events.push(event),
            Output::Wait(_) => return (frames, events),
        }
    }
}

#[test]
fn a_handshake_message_in_pieces_is_put_back_together() {
    let (whole, split) = (exchange(PORT), exchange(SPLIT));

    let request = frames(&split, End::Agent);
    assert_eq!(payloads(request.clone(), 5).len(), 3);
    let (sent, _) = answer(client_role(), &request);
    let response = payloads(frames(&whole, End::Client), 6);
    assert_eq!(payloads(sent, 6), response);

    let response = frames(&split, End::Client);
    assert_eq!(payloads(response.clone(), 6).len(), 2);
    let (_, events) = answer(agent_role(), &response);
    let peer_version = "1.3.0.0".into();
    assert_eq!(events, [Event::Open { peer_version }]);
}

#[test]
fn a_session_of_another_type_is_refused_as_awss_client_refuses_one_it_does_not_know() {
    let exchange = exchange(UNKNOWN);
    let mut client = client(&exchange);

    let events = run(&mut client, End::Client, &exchange);

    let reason = "Unknown session type Unknown".into();
    assert_eq!(events, [Event::Ended(Error::HandshakeFailed(reason))]);
}

#[test]
fn a_client_that_refuses_ends_the_session() {
    let response = frames(&exchange(UNKNOWN), End::Client);

    let (sent, events) = answer(agent_role(), &response);

    assert!(payloads(sent, 7).is_empty());
    let reason = "Failed to process action SessionType: Unknown session type Unknown".into();
    assert_eq!(events, [Event::Ended(Error::HandshakeFailed(reason))]);
}

/// The first message of an end's stream, with another payload. No end reads a
/// digest, so the one it has does not matter.
fn message(by: End, payload: &str) -> Frame {
    let exchange = exchange(UNKNOWN);
    let mut messages = exchange.iter().filter(|sent| sent.by == by);
    let in_stream = |bytes: &&Bytes| bytes[112..116] != [0; 4];
    let message = messages.find_map(|sent| sent.binary().filter(in_stream));
    let mut bytes = message.unwrap()[..116].to_vec();
    bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    bytes.extend_from_slice(payload.as_bytes());
    Frame::Binary(bytes.into())
}

#[test]
fn an_action_the_client_does_not_know_is_answered_as_unsupported() {
    let request = r#"{"AgentVersion":"3.3.0.0","RequestedClientActions":[
        {"ActionType":"KMSEncryption","ActionParameters":{"KMSKeyId":"a","Challenge":"b"}},
        {"ActionType":"SessionType","ActionParameters":{"SessionType":"Port","Properties":{}}}]}"#;

    let (sent, events) = answer(client_role(), &[message(End::Agent, request)]);

    // ActionStatus 3 is `Unsupported` in agent/session/contracts/model.go.
    let response = concat!(
        r#"{"ClientVersion":"1.3.0.0","ProcessedClientActions":["#,
        r#"{"ActionType":"KMSEncryption","ActionStatus":3,"ActionResult":null,"#,
        r#""Error":"Unsupported action KMSEncryption"},"#,
        r#"{"ActionType":"SessionType","ActionStatus":1,"ActionResult":null,"Error":""}],"#,
        r#""Errors":["Unsupported action KMSEncryption"]}"#,
    );
    assert_eq!(payloads(sent, 6), [response]);
    let reason = "Unsupported action KMSEncryption".into();
    assert_eq!(events, [Event::Ended(Error::HandshakeFailed(reason))]);
}

/// Why a session with one message of a handshake ended.
fn failure(role: Role, messages: &[Frame]) -> String {
    let (_, events) = answer(role, messages);
    match &events[..] {
        [Event::Ended(Error::HandshakeFailed(reason))] => reason.clone(),
        _ => panic!("{events:?}"),
    }
}

#[test]
fn a_handshake_message_that_cannot_be_read_ends_the_session() {
    for unreadable in ["no JSON", "{}", "[]", r#"{"AgentVersion":1}"#] {
        for (by, role) in [(End::Agent, client_role()), (End::Client, agent_role())] {
            let reason = failure(role, &[message(by, unreadable)]);
            assert_eq!(reason, "a message that cannot be read", "{unreadable}");
        }
    }
}

#[test]
fn a_handshake_message_that_goes_on_and_on_ends_the_session() {
    for (by, role) in [(End::Agent, client_role()), (End::Client, agent_role())] {
        let endless = format!("{{\"{}", "a".repeat(16 * 1024));
        let reason = failure(role, &[message(by, &endless)]);
        assert_eq!(reason, "a message that is too long");
    }
}

#[test]
fn a_handshake_that_is_complete_before_a_request_ends_the_session() {
    let complete = exchange(PORT)[7].frame.clone();
    let Frame::Binary(complete) = complete else {
        panic!("a message");
    };
    let mut complete = complete.to_vec();
    complete[48..56].fill(0);

    let reason = failure(client_role(), &[Frame::Binary(complete.into())]);

    assert_eq!(reason, "complete before it began");
}

#[test]
fn a_request_with_no_session_type_ends_the_session() {
    let request = r#"{"AgentVersion":"3.3.0.0","RequestedClientActions":[]}"#;

    let reason = failure(client_role(), &[message(End::Agent, request)]);

    assert_eq!(reason, "no session type");
}

#[test]
fn json_is_escaped_as_awss_code_escapes_it() {
    let Role::Agent {
        version,
        instance_id,
        session_id,
        ..
    } = agent_role()
    else {
        panic!("an agent");
    };
    let properties = [
        ("host", "<a&b>\u{2028}\u{8}\u{c}\u{1}\"\u{e9}\\"),
        ("portNumber", "9101"),
    ];
    let role = Role::Agent {
        version,
        instance_id,
        session_id,
        properties: BTreeMap::from(properties.map(|(name, value)| (name.into(), value.into()))),
    };

    let (sent, _) = answer(role, &[]);

    let request = payloads(frames(&exchange(ESCAPED), End::Agent), 5);
    assert_eq!(payloads(sent, 5), request);
}

#[test]
fn the_agents_driver_can_ask_for_a_channel_with_the_id_the_core_opens_it_with() {
    let exchange = exchange(PORT);
    let Frame::Text(open) = &exchange[1].frame else {
        panic!("the agent opens first");
    };

    let client_id = agent(&exchange).client_id();

    assert!(open.ends_with(&format!(r#""ClientId":"{client_id}"}}"#)));
}

#[test]
fn bytes_that_come_before_the_handshake_is_complete_are_passed_over() {
    for (by, role) in [(End::Agent, client_role()), (End::Client, agent_role())] {
        let Frame::Binary(message) = message(by, "too soon") else {
            panic!("a message");
        };
        let mut message = message.to_vec();
        message[112..116].copy_from_slice(&1u32.to_be_bytes());

        let (_, events) = answer(role, &[Frame::Binary(message.into())]);

        assert_eq!(events, []);
    }
}

#[test]
fn a_message_that_cannot_be_read_is_passed_over() {
    let fixtures = exchange(PORT);
    let response = frames(&fixtures, End::Client)[2].clone();
    let Frame::Binary(response) = response else {
        panic!("a message");
    };
    let with = |at: usize, bytes: &[u8]| {
        let mut message = response.to_vec();
        message[at..at + bytes.len()].copy_from_slice(bytes);
        Bytes::from(message)
    };
    let mut bad: Vec<Bytes> = (0..response.len())
        .map(|end| response.slice(..end))
        .collect();
    bad.extend([
        // The header's length, which TestDeserializeReturnsErrorWithInvalidHeaderLength
        // of the agent's agentmessage_test.go has at 0xffffff00.
        with(0, &[0xff, 0xff, 0xff, 0x00]),
        with(0, &[0xff; 4]),
        with(0, &[0; 4]),
        // The message's type.
        with(4, &[b' '; 32]),
        with(4, &[0xff; 32]),
        // The date, which 1970 is not (issue #19).
        with(40, &[0; 8]),
        // The payload's length.
        with(116, &[0xff; 4]),
    ]);

    for message in bad {
        let (sent, events) = answer(agent_role(), &[Frame::Binary(message.clone())]);
        assert_eq!((sent.len(), events.len()), (3, 0), "{message:?}");
    }
    let (sent, events) = answer(agent_role(), &[Frame::Binary(response)]);
    assert_eq!((sent.len(), events.len()), (5, 1));
}

#[test]
fn a_session_ends_when_the_service_closes_its_channel() {
    // What the service sent the agent of the own-agent prototype
    // (`out/step4-attempt6-agent.txt` on `prototype/own-agent`), with words.
    let payload = r#"{"MessageId":"0ddb18ba-a8b6-44ed-9295-544ceeabb7c3",
        "CreatedDate":"2026-12-02T04:44:58.151997010Z",
        "DestinationId":"3b2ef41f-a74e-4e65-be37-5a8d088ac577",
        "SessionId":"session-0123","MessageType":"channel_closed","SchemaVersion":1,
        "Output":"why it closed"}"#;
    for (payload, output) in [(payload, "why it closed"), ("{}", ""), ("no JSON", "")] {
        for (by, role) in [(End::Agent, client_role()), (End::Client, agent_role())] {
            let Frame::Binary(message) = message(by, payload) else {
                panic!("a message");
            };
            let mut message = message.to_vec();
            message[4..36].copy_from_slice(format!("{:32}", "channel_closed").as_bytes());

            let (_, events) = answer(role, &[Frame::Binary(message.into())]);

            let closed = Error::ChannelClosed(output.into());
            assert_eq!(events, [Event::Ended(closed)]);
        }
    }
}
