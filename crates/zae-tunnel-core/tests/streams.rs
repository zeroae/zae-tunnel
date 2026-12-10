//! Streams to the services of a tunnel, between two cores joined in memory.

mod two_cores;

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    num::NonZeroU16,
};

use bytes::Bytes;
use serde_json::json;
use two_cores::{
    End, payload, random, read, stream, time,
    tunnel::{
        Broker, EXPIRES, FIRST_WINDOW, RawChannel, SESSION_BUDGET, START, STREAM_WINDOW, STREAMS,
        TwoTunnels, broker, grant, raw_grant,
    },
};
use zae_tunnel_core::{
    grant::{Fault, Grant, Keys, Protocol, PublicKey, Refusal},
    session,
    tunnel::{CallError, Error, Event, Input, Settings, Stranger, StreamId},
    yamux,
};

#[test]
fn a_stream_to_a_service_carries_bytes_both_ways_and_its_end() {
    let mut cores = TwoTunnels::open(Settings::default());

    let stream = cores.client.open(cores.now, "web").unwrap();
    cores.write_to(End::Client, stream, b"a request");
    cores.finish(End::Client, stream);
    cores.run();

    let opened = Event::Opened {
        stream,
        service: "web".into(),
    };
    assert_eq!(cores.agent.events, [opened]);
    assert_eq!(cores.agent.read[&stream], b"a request");
    assert!(cores.agent.ended.contains(&stream));
    assert!(cores.client.ended.is_empty());

    cores.write_to(End::Agent, stream, b"its answer");
    cores.finish(End::Agent, stream);
    cores.run();

    assert_eq!(cores.client.read[&stream], b"its answer");
    assert!(cores.client.ended.contains(&stream));
    assert_eq!(cores.client.events, []);
}

/// A client that speaks the channel by hand, with a good grant.
fn raw_client() -> RawChannel {
    let raw = RawChannel::client(&broker().sign(&raw_grant()));
    assert!(matches!(raw.core.events[..], [Event::Open { .. }]));
    raw
}

#[test]
fn each_end_says_what_it_supports_when_the_channel_opens() {
    let mut raw = raw_client();
    let reserved = raw.mux.open().unwrap();
    raw.run();
    // A message of type 1, which has the length 1: the end takes those of type 2.
    assert_eq!(raw.read(reserved), [1, 0, 1, 2]);

    let mut raw = RawChannel::agent();
    raw.run();
    let Ok(Some(yamux::Event::Opened(reserved))) = raw.mux.next_event() else {
        panic!("no stream was opened");
    };
    assert_eq!(raw.read(reserved), [1, 0, 2, 3, 4]);
}

/// Opens a stream that the agent is to refuse.
#[track_caller]
fn assert_refused(cores: &mut TwoTunnels, service: &str, reason: Refusal) {
    cores.client.events.clear();
    cores.agent.events.clear();
    let stream = cores.client.open(cores.now, service).unwrap();
    cores.write_to(End::Client, stream, b"too soon");
    cores.run();

    let refused = Event::Refused { stream, reason };
    assert_eq!(cores.client.events, [refused]);
    let write = cores.client.write(cores.now, stream, b"more");
    assert_eq!(write, Err(CallError::NoStream));
    assert_eq!(cores.agent.events, []);
    assert_eq!(cores.agent.read.get(&stream), None);
}

/// Opens a stream that the agent takes.
#[track_caller]
fn assert_opened(cores: &mut TwoTunnels, service: &str) -> StreamId {
    cores.agent.events.clear();
    let stream = cores.client.open(cores.now, service).unwrap();
    cores.run();
    let service = service.into();
    assert_eq!(cores.agent.events, [Event::Opened { stream, service }]);
    stream
}

#[test]
fn a_service_the_session_holds_no_grant_for_is_not_allowed_whether_or_not_the_device_has_it() {
    let mut cores = TwoTunnels::open(Settings::default());
    for service in ["db", "nothing", ""] {
        assert_refused(&mut cores, service, Refusal::ServiceNotAllowed);
    }
    assert_opened(&mut cores, "web");
}

#[test]
fn a_service_the_tunnel_does_not_have_is_unknown_to_a_session_that_holds_a_grant_for_it() {
    let mut cores = TwoTunnels::open(Settings::default());
    cores.services(&["db"]);
    assert_refused(&mut cores, "web", Refusal::ServiceUnknown);

    cores.services(&["db", "web"]);
    let stream = assert_opened(&mut cores, "web");

    // The services change while a stream is open, which goes on.
    cores.services(&[]);
    assert_refused(&mut cores, "web", Refusal::ServiceUnknown);
    cores.write_to(End::Client, stream, b"hello");
    cores.run();
    assert_eq!(cores.agent.read[&stream], b"hello");
}

#[test]
fn an_agents_driver_refuses_a_stream_to_a_service_that_its_device_just_removed() {
    let mut cores = TwoTunnels::open(Settings::default());
    let stream = cores.client.open(cores.now, "web").unwrap();
    cores.run();
    cores.agent.events.clear();

    let unknown = Refusal::ServiceUnknown;
    let refused = cores.agent.tunnel.refuse(time(cores.now), stream, unknown);
    cores.agent.poll(cores.now);
    cores.run();

    assert_eq!(refused, Ok(()));
    let reason = Event::Refused {
        stream,
        reason: unknown,
    };
    assert_eq!(cores.client.events, [reason]);
    assert_eq!(cores.agent.events, []);
    let over = cores.agent.tunnel.write(time(cores.now), stream, b"more");
    assert_eq!(over, Err(CallError::NoStream));
}

#[test]
fn only_an_agent_refuses_a_stream_and_only_one_that_it_has() {
    let mut cores = TwoTunnels::open(Settings::default());
    let stream = cores.client.open(cores.now, "web").unwrap();
    let (now, unknown) = (time(cores.now), Refusal::ServiceUnknown);

    let by_the_client = cores.client.tunnel.refuse(now, stream, unknown);
    let before_it_is_there = cores.agent.tunnel.refuse(now, stream, unknown);

    assert_eq!(by_the_client, Err(CallError::NotTheAgent));
    assert_eq!(before_it_is_there, Err(CallError::NoStream));
}

#[test]
fn a_stream_to_a_service_whose_grant_ran_out_by_the_clock_is_refused() {
    let mut cores = TwoTunnels::open(Settings::default());
    cores.now = EXPIRES * 1000 - 1;
    let stream = assert_opened(&mut cores, "web");
    cores.client.reset(cores.now, stream);
    cores.run();

    cores.now += 1;
    assert_refused(&mut cores, "web", Refusal::GrantExpired);
    // Whether the device has the service is not said.
    cores.services(&[]);
    assert_refused(&mut cores, "web", Refusal::GrantExpired);
    assert_refused(&mut cores, "db", Refusal::ServiceNotAllowed);
}

/// What names a service at the beginning of a stream.
fn name(service: &str) -> Vec<u8> {
    [&[service.len() as u8], service.as_bytes()].concat()
}

#[test]
fn a_refusal_is_a_message_on_the_reserved_stream() {
    let mut raw = raw_client();
    let reserved = raw.mux.open().unwrap();
    raw.run();
    raw.read(reserved);

    // The streams of ids 3 and 5.
    for (service, reason) in [
        ("db", "\"service_not_allowed\""),
        ("web", "\"service_unknown\""),
    ] {
        let none = Input::Services(BTreeSet::new());
        raw.core.handle(raw.now, none);
        let stream = raw.mux.open().unwrap();
        raw.write(stream, &name(service));
        let id = if service == "db" { 3 } else { 5 };
        let body = [&[0, 0, 0, id], reason.as_bytes()].concat();
        let message = [&[4, 0, body.len() as u8], &body[..]].concat();
        assert_eq!(raw.read(reserved), message);
    }
}

#[test]
fn a_stream_to_a_second_service_opens_after_a_further_grant_and_shares_the_session() {
    let mut cores = TwoTunnels::open(Settings::default());
    let web = assert_opened(&mut cores, "web");
    assert_refused(&mut cores, "db", Refusal::ServiceNotAllowed);

    let grant = broker().sign(&cores.grant_for("db"));
    assert_eq!(cores.further_grant(&grant), Ok(()));
    cores.run();
    let granted = Event::Granted {
        service: "db".into(),
    };
    assert_eq!(cores.client.events[1..], [granted]);

    let db = assert_opened(&mut cores, "db");
    cores.write_to(End::Client, web, b"to the web");
    cores.write_to(End::Client, db, b"to the db");
    cores.run();
    cores.write_to(End::Agent, web, b"from the web");
    cores.write_to(End::Agent, db, b"from the db");
    cores.run();
    assert_eq!(cores.agent.read[&web], b"to the web");
    assert_eq!(cores.agent.read[&db], b"to the db");
    assert_eq!(cores.client.read[&web], b"from the web");
    assert_eq!(cores.client.read[&db], b"from the db");

    // The grant itself went inside the encrypted channel.
    for part in grant.split('.') {
        assert!(!cores.appears(part.as_bytes()));
    }
}

#[test]
fn a_client_knows_which_services_its_agent_holds_a_grant_for_that_has_not_run_out() {
    let mut cores = TwoTunnels::open(Settings::default());
    let held = |cores: &mut TwoTunnels, service: &str| {
        cores.client.tunnel.holds_grant(time(cores.now), service)
    };
    assert!(held(&mut cores, "web"));
    assert!(!held(&mut cores, "db"));

    // Not before the agent took it, and not if it did not.
    let grant = Grant {
        expires: EXPIRES - 60,
        ..cores.grant_for("db")
    };
    assert_eq!(cores.further_grant(&broker().sign(&grant)), Ok(()));
    assert!(!held(&mut cores, "db"));
    cores.run();
    assert!(held(&mut cores, "db"));
    let expired = Grant {
        expires: START / 1000,
        ..cores.grant_for("ssh")
    };
    further_grant(&mut cores, &broker().sign(&expired));
    assert!(!held(&mut cores, "ssh"));

    // As long as its agent takes a stream by it.
    cores.now = (EXPIRES - 60) * 1000 - 1;
    assert!(held(&mut cores, "db"));
    let stream = assert_opened(&mut cores, "db");
    cores.client.reset(cores.now, stream);
    cores.run();
    cores.now += 1;
    assert!(!held(&mut cores, "db"));
    assert_refused(&mut cores, "db", Refusal::GrantExpired);
    assert!(held(&mut cores, "web"));

    // An agent has the grants of others.
    let now = time(cores.now);
    assert!(!cores.agent.tunnel.holds_grant(now, "web"));
}

/// What came of a further grant, to two cores whose channel is open.
fn further_grant(cores: &mut TwoTunnels, grant: &str) {
    cores.client.events.clear();
    cores.agent.events.clear();
    assert_eq!(cores.further_grant(grant), Ok(()));
    cores.run();
}

#[test]
fn a_further_grant_that_expired_is_refused_with_its_reason_and_the_session_stays_open() {
    let mut cores = TwoTunnels::open(Settings::default());
    let grant = Grant {
        expires: START / 1000,
        ..cores.grant_for("db")
    };
    further_grant(&mut cores, &broker().sign(&grant));

    let refused = Event::GrantRefused {
        service: "db".into(),
        reason: Refusal::GrantExpired,
    };
    assert_eq!(cores.client.events, [refused]);
    assert_eq!(cores.agent.events, []);
    assert_refused(&mut cores, "db", Refusal::ServiceNotAllowed);
    assert_opened(&mut cores, "web");
}

/// The next message of a raw peer's on the reserved stream, without its header.
fn message(kind: u8, body: &[u8]) -> Vec<u8> {
    let length = u16::try_from(body.len()).unwrap().to_be_bytes();
    [&[kind], &length[..], body].concat()
}

#[test]
fn a_further_grant_for_another_protocol_is_refused_with_its_reason_and_the_session_stays_open() {
    let mut raw = raw_client();
    let reserved = raw.mux.open().unwrap();
    raw.run();
    raw.read(reserved);

    let protocol = Protocol::Unknown("TLS_1_3".into());
    let service = "db".into();
    let grant = Grant {
        protocol,
        service,
        ..raw_grant()
    };
    raw.write(reserved, &message(2, broker().sign(&grant).as_bytes()));
    let refused = message(3, b"\"protocol_unsupported\"");
    assert_eq!(raw.read(reserved), refused);

    let grant = Grant {
        protocol: Protocol::NoiseIk,
        ..grant
    };
    raw.write(reserved, &message(2, broker().sign(&grant).as_bytes()));
    assert_eq!(raw.read(reserved), message(3, b""));
    let stream = raw.mux.open().unwrap();
    raw.write(stream, &name("db"));
    let opened = Event::Opened {
        stream,
        service: "db".into(),
    };
    assert_eq!(raw.core.events[1..], [opened]);
}

/// What the client of two cores gets from its driver as a grant.
type Sign<'a> = dyn Fn(&TwoTunnels) -> String + 'a;

#[test]
fn a_further_grant_that_fails_a_strangers_checks_ends_the_session_without_a_word() {
    let stranger = Broker::new("key-1", 2);
    // Each would be refused with a reason, were it not for that.
    let expired = |cores: &TwoTunnels| Grant {
        expires: 1,
        ..cores.grant_for("db")
    };
    let another_key = |cores: &TwoTunnels| Grant {
        client_key: PublicKey([4; 32]),
        ..expired(cores)
    };
    let another_tunnel = |cores: &TwoTunnels| Grant {
        tunnel: "tunnel-2".into(),
        ..expired(cores)
    };
    // The session is of the first encryption protocol.
    let another_protocol = |cores: &TwoTunnels| Grant {
        protocol: Protocol::NoiseIkHfs,
        ..expired(cores)
    };
    let signs: [(&Sign, Stranger); 4] = [
        (
            &|cores| stranger.sign(&expired(cores)),
            Stranger::Grant(Fault::BadSignature),
        ),
        (
            &|cores| broker().sign(&another_protocol(cores)),
            Stranger::AnotherProtocol,
        ),
        (
            &|cores| broker().sign(&another_key(cores)),
            Stranger::AnotherKey,
        ),
        (
            &|cores| broker().sign(&another_tunnel(cores)),
            Stranger::AnotherTunnel,
        ),
    ];
    for (sign, why) in signs {
        let mut cores = TwoTunnels::open(Settings::default());
        let stream = assert_opened(&mut cores, "web");
        cores.sent.clear();
        let grant = sign(&cores);
        further_grant(&mut cores, &grant);

        assert_eq!(cores.agent.events, [Event::Ended(Error::Stranger(why))]);
        assert_eq!(cores.client.events, []);
        // The session layer acknowledges the one message, and nothing else is sent.
        let sent = cores.sent.iter().filter(|(end, _)| *end == End::Agent);
        let kinds: Vec<_> = sent.map(|(_, message)| read(message).kind).collect();
        assert_eq!(kinds, ["acknowledge"], "{why}");
        let write = cores.agent.write(cores.now, stream, b"more");
        assert_eq!(write, Err(CallError::NoChannel));
    }
}

/// Two cores whose client sent a further grant that a key signed which the agent
/// does not know.
fn unknown_key() -> TwoTunnels {
    let mut cores = TwoTunnels::open(Settings::default());
    let grant = Broker::new("key-2", 2).sign(&cores.grant_for("db"));
    further_grant(&mut cores, &grant);
    assert_eq!(cores.agent.events, [Event::GrantKeysNeeded]);
    assert_eq!(cores.client.events, []);
    cores
}

#[test]
fn the_agent_asks_for_fresh_keys_for_a_further_grant_and_its_streams_go_on_meanwhile() {
    let mut cores = unknown_key();
    let stream = assert_opened(&mut cores, "web");
    cores.write_to(End::Client, stream, b"hello");
    cores.run();
    assert_eq!(cores.agent.read[&stream], b"hello");
    // A grant that comes in meanwhile waits for its turn, and nothing more is asked.
    let expired = Grant {
        expires: 1,
        ..cores.grant_for("web")
    };
    further_grant(&mut cores, &broker().sign(&expired));
    let other = Broker::new("key-3", 3).sign(&cores.grant_for("web"));
    further_grant(&mut cores, &other);
    assert_eq!(cores.agent.events, []);
    assert_eq!(cores.client.events, []);

    let keys = |brokers: &[Broker]| {
        let keys: Vec<_> = brokers.iter().map(Broker::jwk).collect();
        Keys::read(json!({ "keys": keys }).to_string().as_bytes()).unwrap()
    };
    let mut brokers = vec![broker(), Broker::new("key-2", 2)];
    cores.grant_keys(keys(&brokers));
    cores.run();
    let granted = |service: &str| Event::Granted {
        service: service.into(),
    };
    let refused = Event::GrantRefused {
        service: "web".into(),
        reason: Refusal::GrantExpired,
    };
    assert_eq!(cores.client.events, [granted("db"), refused]);
    assert_eq!(cores.agent.events, [Event::GrantKeysNeeded]);

    brokers.push(Broker::new("key-3", 3));
    cores.grant_keys(keys(&brokers));
    cores.run();
    assert_eq!(cores.client.events[2..], [granted("web")]);
    assert_opened(&mut cores, "db");
}

#[test]
fn the_agent_asks_once_for_a_further_grant_and_closes_silently_if_the_keys_do_not_have_it() {
    let mut cores = unknown_key();
    cores.sent.clear();
    cores.grant_keys(broker().keys());
    cores.run();

    let why = Stranger::Grant(Fault::UnknownKey);
    let closed = [Event::GrantKeysNeeded, Event::Ended(Error::Stranger(why))];
    assert_eq!(cores.agent.events, closed);
    assert_eq!(cores.client.events, []);
    assert_eq!(cores.sent.len(), 0);
}

#[test]
fn keys_for_a_further_grant_that_do_not_come_in_15_seconds_are_a_silent_close() {
    let mut cores = unknown_key();
    assert_eq!(cores.agent.next_call, Some(cores.now + 15_000));

    cores.agent.poll(cores.now + 14_999);
    assert_eq!(cores.agent.events, [Event::GrantKeysNeeded]);
    cores.agent.poll(cores.now + 15_000);

    let closed = [Event::GrantKeysNeeded, Event::Ended(Error::KeysTimedOut)];
    assert_eq!(cores.agent.events, closed);
    assert_eq!(cores.agent.outgoing.len(), 0);
    assert_eq!(cores.agent.next_call, None);
}

#[test]
fn keys_that_come_unasked_check_the_grants_that_follow() {
    let mut cores = TwoTunnels::open(Settings::default());
    cores.grant_keys(Broker::new("key-2", 2).keys());
    let grant = Broker::new("key-2", 2).sign(&cores.grant_for("db"));
    further_grant(&mut cores, &grant);
    assert_eq!(cores.agent.events, []);
    assert_opened(&mut cores, "db");
}

/// A client that speaks the channel by hand, with its reserved stream, on which it
/// read all.
fn raw_client_open() -> (RawChannel, StreamId) {
    let mut raw = raw_client();
    let reserved = raw.mux.open().unwrap();
    raw.run();
    raw.read(reserved);
    raw.core.events.clear();
    (raw, reserved)
}

/// An agent that speaks the channel by hand, with the reserved stream.
fn raw_agent_open() -> (RawChannel, StreamId) {
    let mut raw = RawChannel::agent();
    raw.run();
    let Ok(Some(yamux::Event::Opened(reserved))) = raw.mux.next_event() else {
        panic!("no stream was opened");
    };
    raw.read(reserved);
    assert!(matches!(raw.core.events[..], [Event::Open { .. }]));
    raw.core.events.clear();
    (raw, reserved)
}

#[test]
fn an_end_passes_over_a_message_of_a_type_it_does_not_know() {
    let grant = Grant {
        expires: 1,
        ..raw_grant()
    };
    let grant = message(2, broker().sign(&grant).as_bytes());
    let long = [0; 65_535];
    for unknown in [&b""[..], b"\x02\x00\x03abc", &long] {
        for kind in [0, 3, 4, 5, 255] {
            let (mut raw, reserved) = raw_client_open();
            let sent = [message(kind, unknown), grant.clone()].concat();
            for piece in sent.chunks(1 + sent.len() / 3) {
                raw.write(reserved, piece);
            }
            assert_eq!(raw.read(reserved), message(3, b"\"grant_expired\""));
            assert_eq!(raw.core.events, []);
        }
    }

    for kind in [0, 2, 5, 255] {
        let (mut raw, reserved) = raw_agent_open();
        let stream = raw.core.open(raw.now, "web").unwrap();
        let refused = message(4, b"\x00\x00\x00\x03\"service_unknown\"");
        raw.write(reserved, &[message(kind, b"abc"), refused].concat());
        let reason = Refusal::ServiceUnknown;
        assert_eq!(raw.core.events, [Event::Refused { stream, reason }]);
    }
}

#[test]
fn a_message_that_comes_byte_by_byte_is_taken_when_it_is_whole() {
    let (mut raw, reserved) = raw_agent_open();
    let stream = raw.core.open(raw.now, "web").unwrap();
    let refused = message(4, b"\x00\x00\x00\x03\"service_unknown\"");
    for byte in &refused {
        assert_eq!(raw.core.events, []);
        raw.write(reserved, &[*byte]);
    }
    let reason = Refusal::ServiceUnknown;
    assert_eq!(raw.core.events, [Event::Refused { stream, reason }]);
}

#[test]
fn a_refusal_of_a_stream_that_is_not_open_changes_nothing() {
    let (mut raw, reserved) = raw_agent_open();
    let over = raw.core.open(raw.now, "web").unwrap();
    raw.core.reset(raw.now, over);
    let open = raw.core.open(raw.now, "web").unwrap();
    for id in [0, 1, 2, 3, 7] {
        let body = [&[0, 0, 0, id], &b"\"service_unknown\""[..]].concat();
        raw.write(reserved, &message(4, &body));
    }
    assert_eq!(raw.core.events, []);
    assert_eq!(raw.core.write(raw.now, open, b"hello"), Ok(5));
}

#[test]
fn a_message_that_cannot_be_read_ends_the_channel() {
    for body in [
        &b""[..],
        b"\x00\x00\x03",
        b"\x00\x00\x00\x03",
        b"\x00\x00\x00\x03\"no reason\"",
    ] {
        let (mut raw, reserved) = raw_agent_open();
        raw.core.open(raw.now, "web").unwrap();
        raw.write(reserved, &message(4, body));
        assert_eq!(raw.core.events, [Event::Ended(Error::Unreadable)]);
    }

    let (mut raw, reserved) = raw_agent_open();
    let grant = Grant {
        service: "db".into(),
        ..grant(raw.core.tunnel.client_key().unwrap())
    };
    let sent = raw.core.further_grant(raw.now, &broker().sign(&grant));
    assert_eq!(sent, Ok(()));
    raw.write(reserved, &message(3, b"\"no reason\""));
    assert_eq!(raw.core.events, [Event::Ended(Error::Unreadable)]);
}

/// Fails unless the channel ended because of what the other end sent.
#[track_caller]
fn assert_violation(raw: &RawChannel) {
    assert!(
        matches!(
            raw.core.events[..],
            [Event::Ended(
                Error::Violation(_) | Error::Streams(yamux::Error::Violation(_))
            )]
        ),
        "{:?}",
        raw.core.events,
    );
}

#[test]
fn what_the_tunnel_layer_does_not_allow_ends_the_channel() {
    let (mut raw, reserved) = raw_agent_open();
    raw.write(reserved, &message(3, b""));
    assert_violation(&raw);

    // Only a client opens streams.
    let (mut raw, _) = raw_agent_open();
    raw.mux.open().unwrap();
    raw.run();
    assert_violation(&raw);

    for open in [raw_client_open, raw_agent_open] {
        let (mut raw, reserved) = open();
        raw.mux.finish(reserved).unwrap();
        raw.run();
        assert_violation(&raw);

        let (mut raw, reserved) = open();
        raw.mux.reset(reserved);
        raw.run();
        assert_violation(&raw);

        let (mut raw, _) = open();
        raw.put(b"not a frame of yamux");
        assert_violation(&raw);
    }
}

#[test]
fn a_peer_that_goes_away_ends_the_channel() {
    let (mut raw, _) = raw_client_open();
    raw.mux.go_away();
    raw.run();
    assert_eq!(raw.core.events, [Event::Ended(Error::Closed)]);
}

#[test]
fn a_client_that_ends_the_session_tells_the_agent_and_both_lose_their_streams() {
    let mut cores = TwoTunnels::open(Settings::default());
    let stream = assert_opened(&mut cores, "web");
    for end in [End::Client, End::Agent] {
        cores.core(end).held.insert(stream);
        cores.core(end).events.clear();
    }
    cores.write_to(End::Client, stream, b"the last words");
    cores.write_to(End::Agent, stream, b"the last words");
    cores.run();

    let now = cores.now;
    cores.client.close(now);
    assert_eq!(cores.client.events, []);
    cores.run();

    for end in [End::Client, End::Agent] {
        let core = cores.core(end);
        let lost = Event::SessionLost {
            stream,
            error: Error::Closed,
        };
        let ended = [lost, Event::Ended(Error::Closed)];
        assert_eq!(core.events, ended, "{end:?}");
        assert_eq!((core.outgoing.len(), core.next_call), (0, None));
        assert_eq!(core.write(now, stream, b"."), Err(CallError::NoChannel));
        core.read(now, stream);
        assert_eq!(core.read[&stream], b"the last words", "{end:?}");
    }
}

#[test]
fn a_client_ends_the_session_once_the_agent_knows_or_when_that_takes_too_long() {
    // Long after the channel opened.
    let mut cores = TwoTunnels::open(Settings::default());
    cores.now += 60_000;
    let now = cores.now;
    cores.client.handle(now, Input::Disconnected);
    cores.client.events.clear();
    cores.client.close(now);
    cores.client.outgoing.clear();
    assert_eq!(cores.client.events, []);
    let connected = Input::Connected { token: "token" };
    cores.client.handle(now, connected);
    cores.now += 500;
    cores.client.poll(cores.now);
    cores.run();
    for end in [End::Client, End::Agent] {
        let events = &cores.core(end).events;
        assert_eq!(events[..], [Event::Ended(Error::Closed)], "{end:?}");
    }

    let mut cores = TwoTunnels::open(Settings::default());
    let now = cores.now + 60_000;
    cores.client.close(now);
    cores.client.poll(now + 14_999);
    let ended = Event::Ended(Error::Closed);
    assert!(!cores.client.events.contains(&ended));
    cores.client.poll(now + 15_000);
    assert!(cores.client.events.contains(&ended));
    assert_eq!(cores.client.next_call, None);
}

#[test]
fn a_session_whose_channel_is_not_open_ends_at_once_and_an_agent_ends_none() {
    let mut cores = TwoTunnels::new(Settings::default());
    cores.grant();
    cores.connect();
    cores.client.close(cores.now);
    assert_eq!(cores.client.events, [Event::Ended(Error::Closed)]);
    cores.client.close(cores.now);
    assert_eq!(cores.client.events.len(), 1);

    let mut cores = TwoTunnels::open(Settings::default());
    cores.agent.close(cores.now);
    cores.run();
    assert_opened(&mut cores, "web");
}

#[test]
fn what_a_client_had_not_sent_does_not_keep_a_session_that_it_ends() {
    let mut cores = TwoTunnels::open(Settings::default());
    let stream = assert_opened(&mut cores, "web");
    cores.agent.held.insert(stream);
    let more = payload(4 << 20);
    let taken = cores.client.write(cores.now, stream, &more).unwrap();
    assert!(taken < more.len());

    cores.client.close(cores.now);
    cores.run();

    let ended = Event::Ended(Error::Closed);
    assert_eq!(cores.agent.events.last(), Some(&ended));
    assert_eq!(cores.client.events.last(), Some(&ended));
}

#[test]
fn nothing_that_a_stranger_opens_comes_out() {
    let (mut raw, reserved) = raw_client_open();
    let forged = Broker::new("key-1", 2).sign(&raw_grant());
    let forged = message(2, forged.as_bytes());
    assert_eq!(raw.mux.write(reserved, &forged), Ok(forged.len()));
    // In one message of the channel with the grant.
    let mut buffer = [0; 16 * 1024];
    let count = raw.mux.transmit(&mut buffer);
    let stream = raw.mux.open().unwrap();
    raw.mux.write(stream, &name("web")).unwrap();
    let count = count + raw.mux.transmit(&mut buffer[count..]);
    raw.put(&buffer[..count]);

    let why = Stranger::Grant(Fault::BadSignature);
    assert_eq!(raw.core.events, [Event::Ended(Error::Stranger(why))]);
}

#[test]
fn a_stream_is_opened_when_its_services_name_is_whole() {
    let (mut raw, _) = raw_client_open();
    let stream = raw.mux.open().unwrap();
    for byte in name("web") {
        assert_eq!(raw.core.events, []);
        assert_eq!(
            raw.core.write(raw.now, stream, b"."),
            Err(CallError::NoStream)
        );
        raw.write(stream, &[byte]);
    }
    let opened = Event::Opened {
        stream,
        service: "web".into(),
    };
    assert_eq!(raw.core.events, [opened]);
    assert_eq!(raw.core.read.get(&stream), None);

    // With its first bytes, in one message of the channel.
    let stream = raw.mux.open().unwrap();
    raw.write(stream, &[&name("web"), &b"hello"[..]].concat());
    assert_eq!(raw.core.read[&stream], b"hello");
}

#[test]
fn a_stream_that_ends_before_its_services_name_is_whole_is_reset() {
    for sent in [&b""[..], b"\x03we"] {
        let (mut raw, _) = raw_client_open();
        let stream = raw.mux.open().unwrap();
        raw.write(stream, sent);
        raw.mux.finish(stream).unwrap();
        raw.run();
        let mut events = std::iter::from_fn(|| raw.mux.next_event().unwrap());
        assert!(events.any(|event| event == yamux::Event::Reset(stream)));
        assert_eq!(raw.core.events, []);

        let stream = raw.mux.open().unwrap();
        raw.write(stream, sent);
        raw.mux.reset(stream);
        raw.run();
        assert_eq!(raw.core.events, []);
    }
}

#[test]
fn a_name_that_is_not_utf_8_is_no_services() {
    let (mut raw, reserved) = raw_client_open();
    let stream = raw.mux.open().unwrap();
    raw.write(stream, b"\x03w\xffb");
    let body = [&[0, 0, 0, 3], &b"\"service_not_allowed\""[..]].concat();
    assert_eq!(raw.read(reserved), message(4, &body));
    assert_eq!(raw.core.events, []);
}

#[test]
fn only_the_client_opens_streams_and_sends_grants() {
    let mut cores = TwoTunnels::open(Settings::default());
    let open = cores.agent.open(cores.now, "web");
    assert_eq!(open, Err(CallError::NotTheClient));
    let grant = broker().sign(&cores.grant_for("db"));
    let sent = cores.agent.further_grant(cores.now, &grant);
    assert_eq!(sent, Err(CallError::NotTheClient));
}

#[test]
fn a_call_that_cannot_be_made_changes_nothing() {
    let mut cores = TwoTunnels::new(Settings::default());
    let grant = broker().sign(&cores.grant_for("db"));
    let no_channel = Err(CallError::NoChannel);
    assert_eq!(cores.client.open(cores.now, "web"), no_channel);
    assert_eq!(cores.further_grant(&grant), Err(CallError::NoChannel));

    let mut cores = TwoTunnels::open(Settings::default());
    let long = "m".repeat(256);
    let open = cores.client.open(cores.now, &long);
    assert_eq!(open, Err(CallError::ServiceName));
    for grant in [
        "no grant at all".into(),
        broker().sign(&Grant {
            protocol: Protocol::Unknown("TLS_1_3".into()),
            ..cores.grant_for("db")
        }),
        broker().sign(&cores.grant_for(&"m".repeat(60_000))),
    ] {
        let sent = cores.further_grant(&grant);
        assert_eq!(sent, Err(CallError::UnusableGrant));
    }
    cores.run();
    assert_eq!(cores.client.events, []);
    assert_opened(&mut cores, "web");
}

#[test]
fn a_services_name_may_be_255_bytes_long() {
    let mut cores = TwoTunnels::open(Settings::default());
    let long = "m".repeat(255);
    cores.services(&[&long]);
    let grant = broker().sign(&cores.grant_for(&long));
    further_grant(&mut cores, &grant);
    assert_opened(&mut cores, &long);
}

#[test]
fn a_driver_learns_that_the_other_end_has_all_that_a_core_was_given() {
    let mut cores = TwoTunnels::open(Settings::default());
    assert!(cores.client.tunnel.is_delivered());
    let stream = cores.client.open(cores.now, "web").unwrap();
    cores.run();
    assert!(cores.client.tunnel.is_delivered());

    // It is written and not sent, sent and not answered, and then answered.
    let taken = cores.client.tunnel.write(time(cores.now), stream, b"bytes");
    assert_eq!(taken, Ok(5));
    assert!(!cores.client.tunnel.is_delivered());
    cores.client.poll(cores.now);
    assert!(!cores.client.tunnel.is_delivered());
    cores.run();
    assert!(cores.client.tunnel.is_delivered());

    // An end is something too.
    cores.finish(End::Client, stream);
    assert!(!cores.client.tunnel.is_delivered());
    cores.run();
    assert!(cores.client.tunnel.is_delivered());
}

#[test]
fn what_a_stream_has_no_window_for_is_not_delivered() {
    let mut cores = TwoTunnels::open(Settings::default());
    let stream = cores.client.open(cores.now, "web").unwrap();
    cores.agent.held.insert(stream);
    // More than the stream's window.
    for _ in 0..2 * STREAM_WINDOW / (64 * 1024) {
        let taken = cores.client.write(cores.now, stream, &[7; 64 * 1024]);
        taken.unwrap();
        cores.run();
    }
    assert!(!cores.client.tunnel.is_delivered());

    cores.agent.held.clear();
    cores.agent.read(cores.now, stream);
    cores.agent.poll(cores.now);
    cores.run();

    assert!(cores.client.tunnel.is_delivered());
}

#[test]
fn a_stream_that_one_end_resets_is_over_at_the_other() {
    let mut cores = TwoTunnels::open(Settings::default());
    for (end, other) in [(End::Client, End::Agent), (End::Agent, End::Client)] {
        let stream = assert_opened(&mut cores, "web");
        cores.core(other).events.clear();
        let now = cores.now;
        cores.core(end).reset(now, stream);
        cores.run();
        assert_eq!(cores.core(other).events, [Event::Reset(stream)]);
        let write = cores.core(other).write(now, stream, b"more");
        assert_eq!(write, Err(CallError::NoStream));
    }
}

#[test]
fn what_came_in_is_put_out_and_can_be_read_though_the_session_ended() {
    let mut cores = TwoTunnels::open(Settings::default());
    let stream = assert_opened(&mut cores, "web");
    cores.agent.held.insert(stream);
    cores.write_to(End::Client, stream, b"the last words");
    cores.run();
    let closed = close(&cores);
    cores.agent.events.clear();
    cores.agent.handle(cores.now, Input::Message(closed));
    let events = &cores.agent.events[..];
    // The stream says why, in the words of the end.
    let [
        Event::SessionLost {
            stream: lost,
            error,
        },
        Event::Ended(ended),
    ] = events
    else {
        panic!("{events:?}");
    };
    assert_eq!((*lost, error), (stream, ended));

    cores.agent.read(cores.now, stream);
    assert_eq!(cores.agent.read[&stream], b"the last words");
    let read = cores
        .agent
        .tunnel
        .read(time(cores.now), stream, &mut [0; 10]);
    assert_eq!(read, Err(CallError::NoChannel));
}

/// The message with which AWS's service closes a session.
fn close(cores: &TwoTunnels) -> Bytes {
    let (_, like) = cores.sent.last().unwrap();
    let mut message = like[..112].to_vec();
    message[4..36].copy_from_slice(format!("{:<32}", "channel_closed").as_bytes());
    message.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 2]);
    message.extend_from_slice(b"{}");
    message.into()
}

/// The lengths of the messages of the session's that carry a transfer.
fn lengths(settings: Settings) -> Vec<usize> {
    let mut cores = TwoTunnels::open(settings);
    cores.write(End::Client, b".");
    cores.run();
    cores.sent.clear();
    cores.write_all(End::Client, &payload(500_000));
    assert!(cores.agent.bytes()[1..] == payload(500_000));
    let sent = cores.sent.iter().filter(|(end, _)| *end == End::Client);
    let sent: Vec<_> = sent.map(|(_, message)| message.clone()).collect();
    let messages = stream(&sent).into_iter();
    messages.map(|message| message.payload.len()).collect()
}

#[test]
fn a_message_carries_16_kib_in_a_session_with_the_tunnel_layer_and_the_size_is_a_setting() {
    let full = |lengths: &[usize], size| lengths.iter().filter(|it| **it == size).count();

    let lengths_16k = lengths(Settings::default());
    assert_eq!(lengths_16k.iter().max(), Some(&16_384));
    // Each write is taken as one piece of 64 KiB, which ends in a shorter message.
    assert!(full(&lengths_16k, 16_384) >= 24, "{lengths_16k:?}");

    let message_size = NonZeroU16::new(2000).unwrap();
    let settings = Settings {
        session: session::Settings {
            message_size,
            ..Settings::default().session
        },
        ..Settings::default()
    };
    let lengths = lengths(settings);
    assert_eq!(lengths.iter().max(), Some(&2000));
    assert!(full(&lengths, 2000) >= 240, "{lengths:?}");
}

/// A link between two cores that carries 10 MB a second each way, and takes 20 ms,
/// on a clock that only the test moves.
struct Link {
    cores: TwoTunnels,
    /// In microseconds.
    now: u64,
    /// When each direction is free again.
    free: [u64; 2],
    /// What is on its way, by the time it arrives.
    way: BTreeMap<(u64, u64), (End, Bytes)>,
    count: u64,
}

impl Link {
    fn new() -> Link {
        let cores = TwoTunnels::open(Settings::default());
        Link {
            now: cores.now * 1000,
            cores,
            free: [0; 2],
            way: BTreeMap::new(),
            count: 0,
        }
    }

    /// Puts what the cores sent on its way, and moves to the next arrival or to the
    /// next time a core wants to be called.
    fn step(&mut self) {
        for (at, (from, to)) in [(End::Client, End::Agent), (End::Agent, End::Client)]
            .into_iter()
            .enumerate()
        {
            for message in std::mem::take(&mut self.cores.core(from).outgoing) {
                let free = self.free[at].max(self.now) + message.len() as u64 / 10;
                self.free[at] = free;
                self.count += 1;
                self.way.insert((free + 20_000, self.count), (to, message));
            }
        }
        let calls = [End::Client, End::Agent].map(|end| self.cores.core(end).next_call);
        let calls = calls.into_iter().flatten().map(|call| call * 1000);
        let arrival = self.way.keys().next().map(|(time, _)| *time);
        let next = calls.chain(arrival).min().unwrap_or(self.now);
        self.now = self.now.max(next);
        self.cores.now = self.now / 1000;
        let now = self.cores.now;
        for end in [End::Client, End::Agent] {
            self.cores.core(end).poll(now);
        }
        while let Some(entry) = self.way.first_entry()
            && entry.key().0 <= self.now
        {
            let (to, message) = entry.remove();
            self.cores.core(to).handle(now, Input::Message(message));
        }
    }
}

#[test]
fn large_transfers_do_not_stall_a_small_echo() {
    const SIZE: usize = 1 << 20;
    let mut link = Link::new();
    let bulk: Vec<_> = (0..8)
        .map(|_| assert_opened(&mut link.cores, "web"))
        .collect();
    let echo = assert_opened(&mut link.cores, "web");
    let bytes = payload(SIZE);

    let mut written = vec![0; bulk.len()];
    let mut asked = None;
    let mut echoes = Vec::new();
    for _ in 0..200_000 {
        let now = link.cores.now;
        for (stream, written) in bulk.iter().zip(&mut written) {
            let rest = &bytes[*written..];
            *written += link.cores.client.write(now, *stream, rest).unwrap();
        }
        match asked {
            None => {
                asked = Some(link.now);
                link.cores.write_to(End::Client, echo, b"echo");
            }
            Some(began) if link.cores.client.read.remove(&echo).is_some() => {
                echoes.push((link.now - began) / 1000);
                asked = None;
            }
            Some(_) => {}
        }
        if let Some(read) = link.cores.agent.read.remove(&echo) {
            link.cores.write_to(End::Agent, echo, &read);
        }
        link.step();
        let read = |stream| link.cores.agent.read.get(stream).map_or(0, Vec::len);
        if bulk.iter().all(|stream| read(stream) == SIZE) {
            break;
        }
    }

    for stream in &bulk {
        assert!(link.cores.agent.read[stream] == bytes);
    }
    let seconds = (link.now / 1000 - START) as f64 / 1000.0;
    assert!(seconds > 0.8, "the link was not full: {seconds}");
    // What the session layer has on its way is 1 MiB, which is 105 ms of the link.
    assert!(echoes.len() > 5, "{echoes:?}");
    assert!(echoes.iter().all(|millis| *millis < 300), "{echoes:?}");
    println!("{seconds} s, echoes of {echoes:?} ms");
}

/// Writes to a stream until it takes no more, and says how much it took.
fn write_all_it_takes(cores: &mut TwoTunnels, end: End, stream: StreamId) -> usize {
    let bytes = payload(64 * 1024);
    let mut written = 0;
    for _ in 0..10_000 {
        let now = cores.now;
        let count = cores.core(end).write(now, stream, &bytes).unwrap();
        written += count;
        cores.run();
        if count == 0 {
            return written;
        }
    }
    panic!("a stream that is not read takes all it is given");
}

/// Opens so many streams, of which the other end reads the first window of each, and
/// then stops reading them. Says what that end then holds of them, unread, once an
/// end has written to each of them all it takes.
fn hold_streams(cores: &mut TwoTunnels, end: End, count: usize) -> usize {
    let other = match end {
        End::Client => End::Agent,
        End::Agent => End::Client,
    };
    let streams: Vec<_> = (0..count).map(|_| assert_opened(cores, "web")).collect();
    let chunk = payload(64 * 1024);
    for stream in &streams {
        for _ in 0..FIRST_WINDOW / chunk.len() {
            cores.write_to(end, *stream, &chunk);
            cores.run();
        }
        assert_eq!(cores.core(other).read[stream].len(), FIRST_WINDOW);
    }
    cores.core(other).held.extend(streams.iter().copied());
    // What waits to go out at the writing end is not held at the other.
    let waits = 64 * 1024;
    let written = streams
        .iter()
        .map(|stream| write_all_it_takes(cores, end, *stream));
    written.map(|written| written - waits).sum()
}

#[test]
fn what_an_end_holds_of_streams_nobody_reads_stays_under_the_sessions_budget() {
    for end in [End::Client, End::Agent] {
        let mut cores = TwoTunnels::open(Settings::default());
        // As many as the client may open beside its reserved stream.
        let count = STREAMS - 1;
        let held = hold_streams(&mut cores, end, count);
        assert!(held <= SESSION_BUDGET, "{end:?} sent {held} bytes");
        // Their windows grew past the first, into the budget.
        assert!(held > count * FIRST_WINDOW, "{end:?} sent {held} bytes");
    }
}

#[test]
fn a_stream_that_is_read_goes_on_when_the_sessions_budget_is_held_by_streams_nobody_reads() {
    for (end, other) in [(End::Client, End::Agent), (End::Agent, End::Client)] {
        let mut cores = TwoTunnels::open(Settings::default());
        let count = STREAMS - 2;
        let held = hold_streams(&mut cores, end, count);
        assert!(held > count * FIRST_WINDOW, "{end:?} sent {held} bytes");

        let read = assert_opened(&mut cores, "web");
        let bytes = payload(4 * STREAM_WINDOW);
        let mut written = 0;
        for _ in 0..10_000 {
            let now = cores.now;
            written += cores.core(end).write(now, read, &bytes[written..]).unwrap();
            cores.run();
            if written == bytes.len() {
                break;
            }
        }
        assert_eq!(cores.core(other).read[&read], bytes);
    }
}

#[test]
fn a_stream_that_is_not_read_stalls_no_other_and_is_held_up_itself() {
    for (end, other) in [(End::Client, End::Agent), (End::Agent, End::Client)] {
        let mut cores = TwoTunnels::open(Settings::default());
        let held = assert_opened(&mut cores, "web");
        let echo = assert_opened(&mut cores, "web");
        cores.core(other).held.insert(held);

        let bytes = payload(2 * STREAM_WINDOW);
        let mut written = 0;
        for _ in 0..1000 {
            let now = cores.now;
            let count = cores.core(end).write(now, held, &bytes[written..]).unwrap();
            written += count;
            cores.run();
            if count == 0 {
                break;
            }
        }
        // The window of a stream that was never read, and what waits to go out.
        assert_eq!(written, FIRST_WINDOW + 64 * 1024);

        cores.write_to(end, echo, b"echo");
        cores.run();
        assert_eq!(cores.core(other).read[&echo], b"echo");
        cores.write_to(other, echo, b"ohce");
        cores.run();
        assert_eq!(cores.core(end).read[&echo], b"ohce");

        // It goes on when it is read, and an event says when it takes more.
        cores.core(other).held.clear();
        let now = cores.now;
        cores.core(end).events.clear();
        cores.core(other).read(now, held);
        cores.core(other).poll(now);
        cores.run();
        assert_eq!(cores.core(end).events, [Event::Writable(held)]);
        for _ in 0..1000 {
            let now = cores.now;
            written += cores.core(end).write(now, held, &bytes[written..]).unwrap();
            cores.run();
            if written == bytes.len() {
                break;
            }
        }
        assert!(cores.core(other).read[&held] == bytes);
    }
}

/// A grant of the raw client's for a service, as a message.
fn grant_message(service: &str, expires: u64) -> Vec<u8> {
    let grant = Grant {
        service: service.into(),
        expires,
        ..raw_grant()
    };
    message(2, broker().sign(&grant).as_bytes())
}

#[test]
fn a_session_holds_grants_for_256_services_and_no_more() {
    let (mut raw, reserved) = raw_client_open();
    for count in 1..256 {
        raw.write(reserved, &grant_message(&format!("m{count}"), EXPIRES));
        assert_eq!(raw.read(reserved), message(3, b""));
    }
    // For one of them again, it takes the place of the first.
    raw.write(reserved, &grant_message("m1", EXPIRES + 1));
    assert_eq!(raw.read(reserved), message(3, b""));
    assert_eq!(raw.core.events, []);

    raw.write(reserved, &grant_message("m256", EXPIRES));
    assert_eq!(raw.read(reserved), b"");
    assert_violation(&raw);
}

#[test]
fn a_grant_that_ran_out_leaves_its_place_to_another() {
    let (mut raw, reserved) = raw_client_open();
    for count in 1..256 {
        raw.write(reserved, &grant_message(&format!("m{count}"), EXPIRES + 1));
    }
    raw.read(reserved);
    // The one of the handshake ran out.
    raw.now = EXPIRES * 1000;
    raw.write(reserved, &grant_message("m256", EXPIRES + 1));
    assert_eq!(raw.read(reserved), message(3, b""));
    assert_eq!(raw.core.events, []);
}

#[test]
fn a_grant_that_is_shown_after_a_longer_one_does_not_shorten_it() {
    let (mut raw, reserved) = raw_client_open();
    raw.write(reserved, &grant_message("web", EXPIRES + 1));
    raw.write(reserved, &grant_message("web", EXPIRES));
    raw.now = EXPIRES * 1000;
    let stream = raw.mux.open().unwrap();
    raw.write(stream, &name("web"));
    assert!(matches!(raw.core.events[..], [Event::Opened { .. }]));
}

#[test]
fn no_more_than_256_further_grants_wait_for_an_answer() {
    let (mut raw, reserved) = raw_agent_open();
    let grant = grant(raw.core.tunnel.client_key().unwrap());
    let grant = broker().sign(&grant);
    for _ in 0..256 {
        assert_eq!(raw.core.further_grant(raw.now, &grant), Ok(()));
        raw.run();
        raw.read(reserved);
    }
    let sent = raw.core.further_grant(raw.now, &grant);
    assert_eq!(sent, Err(CallError::TooManyGrants));

    raw.write(reserved, &message(3, b""));
    let granted = Event::Granted {
        service: "web".into(),
    };
    assert_eq!(raw.core.events, [granted]);
    assert_eq!(raw.core.further_grant(raw.now, &grant), Ok(()));
}

#[test]
fn no_more_than_64_kib_of_further_grants_wait_to_go_out() {
    let mut cores = TwoTunnels::open(Settings::default());
    let grant = broker().sign(&cores.grant_for(&"m".repeat(40_000)));
    // The agent gets none of them, so the session's window fills, and the stream's.
    let mut sent = 0;
    while cores.further_grant(&grant).is_ok() {
        sent += grant.len();
        assert!(sent < 1 << 20, "{sent}");
    }
    assert_eq!(cores.further_grant(&grant), Err(CallError::TooManyGrants));
    assert_opened(&mut cores, "web");
}

#[test]
fn no_further_grant_is_sent_to_an_agent_that_says_it_takes_none() {
    for (takes, sent) in [
        (&b"\x02"[..], Ok(())),
        (b"\x07\x02", Ok(())),
        (b"", Err(CallError::Unsupported)),
        (b"\x03\x07", Err(CallError::Unsupported)),
    ] {
        let (mut raw, reserved) = raw_agent_open();
        raw.write(reserved, &message(1, takes));
        let grant = grant(raw.core.tunnel.client_key().unwrap());
        let grant = broker().sign(&grant);
        assert_eq!(raw.core.further_grant(raw.now, &grant), sent);
    }
}

#[test]
fn refusals_that_a_client_does_not_read_wait_and_come_when_it_does() {
    let (mut raw, reserved) = raw_client_open();
    let mut open = VecDeque::new();
    for count in 0..20_000 {
        // It knows it has no more streams than it may, whatever becomes of them.
        if open.len() == 100 {
            raw.mux.reset(open.pop_front().unwrap());
        }
        let Ok(stream) = raw.mux.open() else {
            break;
        };
        raw.mux.write(stream, &name("db")).unwrap();
        open.push_back(stream);
        if count % 50 == 0 {
            raw.run();
        }
    }
    raw.run();
    assert_eq!(raw.core.events, []);
    // The stream's window is full: only now does it read.
    let mut read = Vec::new();
    for _ in 0..1000 {
        let more = raw.read(reserved);
        if more.is_empty() {
            break;
        }
        read.extend_from_slice(&more);
        raw.run();
    }
    assert!(read.len() > 300 * 1024, "{}", read.len());
    // Each of those that are open was refused, or had no place.
    let reason = b"\"service_not_allowed\"";
    for message in read.chunks(3 + 4 + reason.len()) {
        assert_eq!(message[..3], [4, 0, 25]);
        assert_eq!(&message[7..], reason);
        let id = u32::from_be_bytes(message[3..7].try_into().unwrap());
        let refused = format!("StreamId({id})");
        open.retain(|stream| format!("{stream:?}") != refused);
    }
    while let Ok(Some(event)) = raw.mux.next_event() {
        open.retain(|stream| event != yamux::Event::Reset(*stream));
    }
    assert_eq!(open, []);

    let stream = raw.mux.open().unwrap();
    raw.write(stream, &name("web"));
    assert!(matches!(raw.core.events[..], [Event::Opened { .. }]));
}

/// Refusals that a client does not read keep its going away from being seen, and
/// nothing can be sent on streams that are over.
#[test]
fn a_client_that_reads_no_refusals_and_goes_away_is_not_pinged() {
    let (mut raw, _) = raw_client_open();
    let mut open = VecDeque::new();
    for count in 0..20_000 {
        if open.len() == 100 {
            raw.mux.reset(open.pop_front().unwrap());
        }
        let Ok(stream) = raw.mux.open() else {
            break;
        };
        raw.mux.write(stream, &name("db")).unwrap();
        open.push_back(stream);
        if count % 50 == 0 {
            raw.run();
        }
    }
    raw.mux.go_away();
    raw.run();
    assert_eq!(raw.core.events, []);

    raw.now += 60_000;
    raw.core.poll(raw.now);
    // But for its grant.
    assert_eq!(raw.core.next_call, Some(EXPIRES * 1000));
}

#[test]
fn a_client_whose_further_grants_are_not_read_goes_on_with_its_streams() {
    let (mut raw, _) = raw_agent_open();
    let service = "m".repeat(40_000);
    let grant = Grant {
        service,
        ..grant(raw.core.tunnel.client_key().unwrap())
    };
    let grant = broker().sign(&grant);
    for _ in 0..100 {
        let _ = raw.core.further_grant(raw.now, &grant);
        raw.run();
    }
    let sent = raw.core.further_grant(raw.now, &grant);
    assert_eq!(sent, Err(CallError::TooManyGrants));

    let stream = raw.core.open(raw.now, "web").unwrap();
    raw.run();
    raw.write(stream, b"hello");
    assert_eq!(raw.core.read[&stream], b"hello");
}

/// A frame of yamux, with what it carries.
fn frame(kind: u8, flags: u8, stream: u32, bytes: &[u8]) -> Vec<u8> {
    let length = (bytes.len() as u32).to_be_bytes();
    let header = [&[0, kind, 0, flags], &stream.to_be_bytes()[..], &length].concat();
    [&header, bytes].concat()
}

#[test]
fn a_hostile_peer_inside_the_channel_does_not_break_a_core() {
    let grants = [
        broker().sign(&raw_grant()),
        broker().sign(&Grant {
            expires: 1,
            ..raw_grant()
        }),
        Broker::new("key-2", 2).sign(&raw_grant()),
    ];
    let (mut ended, mut opened, mut refused) = (0, 0, 0);
    for seed in 0..100 {
        let mut random = random(seed);
        let mut below = |limit: usize| {
            let mut bytes = [0; 2];
            random(&mut bytes);
            usize::from(u16::from_be_bytes(bytes)) % limit
        };
        let client = below(2) == 0;
        let (mut raw, reserved) = match client {
            true => raw_client_open(),
            false => raw_agent_open(),
        };
        let mut next = 3;
        for _ in 0..80 {
            let stream = 1 + 2 * below(8) as u32;
            let sent = match below(60) {
                0 => (0..below(40)).map(|_| below(256) as u8).collect(),
                1 => frame(below(4) as u8, below(16) as u8, stream, b""),
                2..10 => {
                    let grant = &grants[below(3)];
                    frame(0, 0, 1, &message(2, grant.as_bytes()))
                }
                10..20 => {
                    let body = [&[0, 0, 0, stream as u8], &b"\"service_unknown\""[..]].concat();
                    frame(0, 0, 1, &message(4 + below(2) as u8, &body))
                }
                // It cannot be read, or answers nothing.
                20 => frame(0, 0, 1, &message(3 + below(2) as u8, b"")),
                21..40 if client => {
                    next += 2;
                    let names = [
                        &b"\x03web"[..],
                        b"\x03webhello",
                        b"\x02db",
                        b"\x03w",
                        b"\xff",
                        b"",
                    ];
                    let bytes = names[below(6)];
                    let flags = [1, 1, 5][below(3)];
                    frame(0, flags, next - 2, bytes)
                }
                // Streams of the other end's, or that are not there.
                40..50 => frame(1, [0, 4, 8][below(3)], stream.max(3), b""),
                _ => frame(0, [0, 0, 4][below(3)], stream.max(3), b"eb"),
            };
            raw.put(&sent);
            let now = raw.now;
            match raw.core.events.pop() {
                Some(Event::Opened { stream, .. }) => {
                    opened += 1;
                    let _ = raw.core.write(now, stream, b"hello");
                    let _ = raw.core.finish(now, stream);
                }
                Some(Event::GrantKeysNeeded) => {
                    let keys = [broker().keys(), Broker::new("key-2", 2).keys()];
                    let keys = keys[below(2)].clone();
                    raw.core.handle(now, Input::GrantKeys(keys));
                }
                Some(Event::Refused { .. }) => refused += 1,
                Some(Event::Ended(_)) => {
                    ended += 1;
                    assert_eq!(raw.core.next_call, None);
                    break;
                }
                _ => {}
            }
            if !client {
                let _ = raw.core.open(now, "web");
            }
            let taken = raw.take();
            raw.mux.receive(&taken);
            raw.read(reserved);
        }
    }
    assert!(ended > 50, "{ended} ended");
    assert!(opened > 50, "{opened} opened");
    assert!(refused > 10, "{refused} refused");
}

/// The agent would end the session, and the streams of all the other services.
#[test]
fn a_client_asks_for_no_more_services_than_a_session_holds_grants_for() {
    let mut cores = TwoTunnels::open(Settings::default());
    for count in 1..256 {
        let grant = broker().sign(&cores.grant_for(&format!("m{count}")));
        assert_eq!(cores.further_grant(&grant), Ok(()), "{count}");
        cores.run();
    }
    let one_more = broker().sign(&cores.grant_for("m256"));
    assert_eq!(
        cores.further_grant(&one_more),
        Err(CallError::TooManyGrants)
    );
    // For a service that it has a grant for, it is not one more.
    let again = broker().sign(&cores.grant_for("m1"));
    assert_eq!(cores.further_grant(&again), Ok(()));
    cores.run();
    assert_eq!(cores.agent.events, []);

    // Those that ran out leave their places.
    cores.now = EXPIRES * 1000;
    let grant = Grant {
        expires: EXPIRES + 1,
        ..cores.grant_for("m256")
    };
    assert_eq!(cores.further_grant(&broker().sign(&grant)), Ok(()));
    cores.run();
    assert_eq!(cores.agent.events, []);
}

#[test]
fn a_grant_that_was_refused_is_none_of_those_the_session_holds() {
    let mut cores = TwoTunnels::open(Settings::default());
    // The agent's clock is ahead of the client's.
    cores.agent.poll(START + 2000);
    for count in 1..256 {
        let service = format!("m{count}");
        let grant = Grant {
            expires: START / 1000 + 1,
            ..cores.grant_for(&service)
        };
        further_grant(&mut cores, &broker().sign(&grant));
        let reason = Refusal::GrantExpired;
        let refused = Event::GrantRefused { service, reason };
        assert_eq!(cores.client.events, [refused]);
    }
    let grant = broker().sign(&cores.grant_for("m256"));
    further_grant(&mut cores, &grant);
    let service = "m256".into();
    assert_eq!(cores.client.events, [Event::Granted { service }]);
}
