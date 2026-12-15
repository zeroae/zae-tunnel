//! The encrypted channel between two cores joined in memory.

mod two_cores;

use std::{cell::RefCell, mem, num::NonZeroU16, rc::Rc};

use bytes::Bytes;
use serde_json::Value;
use sha2::{Digest, Sha256};
use two_cores::{
    End, Random, payload, random, read, stream, time,
    tunnel::{
        Broker, Core, EXPIRES, RawClient, START, TwoTunnels, agent_accepting, agent_role, broker,
        client_role, first_message, framed, grant, raw_grant, tunnel_key,
    },
};
use zae_tunnel_core::{
    grant::{Fault, Grant, Protocol, PublicKey, Refusal},
    session::{self, Frame},
    tunnel::{Error, Event, Input, Output, SecretKey, Settings, Stranger, Tunnel},
};

#[test]
fn two_cores_carry_bytes_that_the_session_layer_holds_only_as_ciphertext() {
    let mut cores = TwoTunnels::new(Settings::default());
    cores.grant();
    cores.connect();
    cores.run();
    let open = |version: &str| Event::Open {
        peer_version: version.into(),
    };
    assert_eq!(cores.client.events, [open("3.3.5828.0")]);
    assert_eq!(cores.agent.events, [open("1.2.896.0")]);

    let [request, response] = [&b"a request of the app's"[..], b"the answer it gets"];
    assert_eq!(cores.write(End::Client, request), request.len());
    assert_eq!(cores.write(End::Agent, response), response.len());
    cores.run();

    assert_eq!(cores.agent.bytes(), request);
    assert_eq!(cores.client.bytes(), response);
    assert!(!cores.appears(request));
    assert!(!cores.appears(response));
    assert!(!cores.appears(b"eyJ"), "the grant itself");
}

#[test]
fn two_cores_open_a_session_with_the_hybrid_key_exchange_and_carry_streams_both_ways() {
    let mut cores = TwoTunnels::new(Settings::default());
    cores.grant_of(Protocol::NoiseIkHfs);
    cores.connect();
    cores.run();
    for core in [&cores.client, &cores.agent] {
        assert!(
            matches!(core.events[..], [Event::Open { .. }]),
            "{:?}",
            core.events
        );
    }

    let [request, response] = [payload(100_000), payload(70_000)];
    cores.write_all(End::Client, &request);
    cores.write_all(End::Agent, &response);
    assert_eq!(cores.agent.bytes(), request);
    assert_eq!(cores.client.bytes(), response);
    assert!(!cores.appears(&request[..64]));
    assert!(!cores.appears(&response[..64]));
}

/// Two cores whose agent's tunnel accepts these encryption protocols, in this order, and
/// whose client has a grant for that one.
fn accepting(protocols: &[Protocol], protocol: Protocol) -> TwoTunnels {
    let mut cores = TwoTunnels::of(
        Core::new(client_role(), Settings::default(), random(1)),
        Core::new(agent_accepting(protocols), Settings::default(), random(2)),
    );
    cores.grant_of(protocol);
    cores.connect();
    cores.run();
    cores
}

#[test]
fn an_agent_that_accepts_both_protocols_goes_on_with_whichever_a_clients_first_message_is_in() {
    let both = [Protocol::NoiseIk, Protocol::NoiseIkHfs];
    let other_way = [Protocol::NoiseIkHfs, Protocol::NoiseIk];
    for accepts in [both, other_way] {
        // What the agent's answer holds beside its empty payload says which it answered in.
        for (protocol, answer) in [(Protocol::NoiseIk, 48), (Protocol::NoiseIkHfs, 1152)] {
            let mut cores = accepting(&accepts, protocol.clone());
            let case = format!("{protocol:?}, of {accepts:?}");
            for core in [&cores.client, &cores.agent] {
                assert!(matches!(core.events[..], [Event::Open { .. }]), "{case}");
            }
            assert_eq!(
                first_of(&carried(&cores, End::Agent)).len(),
                2 + answer,
                "{case}"
            );

            cores.write_all(End::Client, b"a request");
            cores.write_all(End::Agent, b"its answer");
            assert_eq!(cores.agent.bytes(), b"a request", "{case}");
            assert_eq!(cores.client.bytes(), b"its answer", "{case}");
        }
    }
}

#[test]
fn an_agent_that_accepts_the_second_protocol_alone_closes_silently_on_a_message_of_the_first() {
    let cores = accepting(&[Protocol::NoiseIkHfs], Protocol::NoiseIk);
    assert_silent_close(&cores, Stranger::FirstMessage);

    let cores = accepting(&[Protocol::NoiseIkHfs], Protocol::NoiseIkHfs);
    assert!(matches!(cores.agent.events[..], [Event::Open { .. }]));
}

/// As after a person at its device required the hybrid key exchange (ADR-0003-001, decision 9).
#[test]
fn an_agent_told_that_its_tunnel_accepts_the_second_protocol_alone_ends_a_session_of_the_first() {
    let both = [Protocol::NoiseIk, Protocol::NoiseIkHfs];
    let second = || Input::Protocols(vec![Protocol::NoiseIkHfs]);

    let mut first = accepting(&both, Protocol::NoiseIk);
    first.write_all(End::Client, b"a request");
    first.agent.events.clear();
    first.agent.handle(first.now, second());
    assert_eq!(first.agent.events, [Event::Ended(Error::NotAccepted)]);
    assert_eq!(first.write(End::Agent, b"its answer"), 0);
    first.run();
    assert_eq!(first.client.bytes(), b"");

    let mut kept = accepting(&both, Protocol::NoiseIkHfs);
    kept.agent.events.clear();
    kept.agent.handle(kept.now, second());
    assert_eq!(kept.agent.events, []);
    kept.write_all(End::Client, b"a request");
    kept.write_all(End::Agent, b"its answer");
    assert_eq!(kept.agent.bytes(), b"a request");
    assert_eq!(kept.client.bytes(), b"its answer");

    // Before a client's first message, the core reads it with the protocols it has now.
    let mut listening = TwoTunnels::of(
        Core::new(client_role(), Settings::default(), random(1)),
        Core::new(agent_accepting(&both), Settings::default(), random(2)),
    );
    listening.agent.handle(listening.now, second());
    listening.grant_of(Protocol::NoiseIk);
    listening.connect();
    listening.run();
    assert_silent_close(&listening, Stranger::FirstMessage);
}

fn message_size(size: u16) -> Settings {
    Settings {
        session: session::Settings {
            message_size: NonZeroU16::new(size).unwrap(),
            ..session::Settings::default()
        },
        ..Settings::default()
    }
}

#[test]
fn the_handshake_completes_when_its_messages_are_split() {
    for size in [1, 2, 3, 100, 1024] {
        let mut cores = TwoTunnels::open(message_size(size));
        cores.write(End::Client, &payload(300));
        cores.write(End::Agent, &payload(300));
        cores.run();
        assert_eq!(cores.agent.bytes(), payload(300));
        assert_eq!(cores.client.bytes(), payload(300));
    }
}

#[test]
fn a_write_longer_than_one_message_of_the_channel_is_carried() {
    let mut cores = TwoTunnels::open(message_size(16 * 1024));
    for end in [End::Client, End::Agent] {
        cores.write_all(end, &payload(300_000));
    }
    assert!(cores.agent.bytes() == payload(300_000));
    assert!(cores.client.bytes() == payload(300_000));
}

/// A message of a stream, with another payload.
fn with_payload(message: &Bytes, payload: &[u8]) -> Bytes {
    let mut message = message[..120].to_vec();
    message[80..112].copy_from_slice(&Sha256::digest(payload));
    message[116..].copy_from_slice(&(payload.len() as u32).to_be_bytes());
    message.extend_from_slice(payload);
    message.into()
}

#[test]
fn messages_of_the_channel_that_arrive_together_are_taken_apart() {
    let mut cores = TwoTunnels::open(Settings::default());
    for bytes in ["one, ", "two, ", "three"] {
        cores.write(End::Client, bytes.as_bytes());
    }

    cores.run_over(|_, messages| {
        let [first, second, third] = &messages[..] else {
            return messages;
        };
        let [one, two, three] = [first, second, third].map(|message| read(message).payload);
        let (head, tail) = three.split_at(10);
        vec![
            with_payload(first, &[&one[..], &two, head].concat()),
            with_payload(second, b""),
            with_payload(third, tail),
        ]
    });

    assert_eq!(cores.agent.bytes(), b"one, two, three");
}

/// What came of a client that shows a grant, which is made from the one that the
/// broker would give it.
fn show(sign: impl FnOnce(Grant) -> String) -> TwoTunnels {
    let mut cores = TwoTunnels::new(Settings::default());
    let grant = grant(cores.client.tunnel.client_key().unwrap());
    cores.grant_with(&sign(grant));
    cores.connect();
    cores.run();
    cores
}

/// The messages of the agent's, but for what the session layer sends for itself:
/// its two messages of AWS's handshake and its acknowledgements.
fn answers(cores: &TwoTunnels) -> Vec<Bytes> {
    let sent = cores.sent.iter().filter(|(end, _)| *end == End::Agent);
    let sent: Vec<_> = sent.map(|(_, message)| message.clone()).collect();
    let answers = stream(&sent).into_iter().skip(2);
    answers.map(|message| message.payload).collect()
}

/// Fails unless the agent's core closed without a word, for this reason of its own.
#[track_caller]
fn assert_silent_close(cores: &TwoTunnels, why: Stranger) {
    assert_eq!(cores.agent.events, [Event::Ended(Error::Stranger(why))]);
    assert_eq!(cores.client.events, []);
    assert_eq!(answers(cores).len(), 0);
}

#[test]
fn a_client_that_does_not_hold_the_grants_key_gets_a_silent_close() {
    let cores = show(|grant| {
        let client_key = PublicKey([4; 32]);
        broker().sign(&Grant {
            client_key,
            ..grant
        })
    });
    assert_silent_close(&cores, Stranger::AnotherKey);
}

#[test]
fn a_grant_with_a_bad_or_missing_signature_gets_a_silent_close() {
    let cores = show(|grant| Broker::new("key-1", 2).sign(&grant));
    assert_silent_close(&cores, Stranger::Grant(Fault::BadSignature));

    let cores = show(|grant| format!("{}.", grant.signing_input("key-1")));
    assert_silent_close(&cores, Stranger::Grant(Fault::BadSignature));
}

#[test]
fn a_grant_for_another_tunnel_gets_a_silent_close() {
    let cores = show(|grant| {
        let tunnel = "tunnel-2".into();
        broker().sign(&Grant { tunnel, ..grant })
    });
    assert_silent_close(&cores, Stranger::AnotherTunnel);
}

/// Fails unless the agent's core refused the client with this reason, which the
/// session layer holds only as ciphertext.
#[track_caller]
fn assert_refused(cores: &TwoTunnels, reason: Refusal, name: &str) {
    let refused = [Event::Ended(Error::Refused(reason))];
    assert_eq!(cores.client.events, refused);
    assert_eq!(cores.agent.events, refused);
    assert_eq!(answers(cores).len(), 1);
    assert!(!cores.appears(name.as_bytes()));
}

/// What came of a client that shows a good grant at a time in milliseconds.
fn show_at(now: u64) -> TwoTunnels {
    let mut cores = TwoTunnels::new(Settings::default());
    cores.now = now;
    cores.grant();
    cores.connect();
    cores.run();
    cores
}

#[test]
fn a_grant_that_expired_by_the_clock_the_core_was_passed_is_refused_with_its_reason() {
    let cores = show_at(EXPIRES * 1000 - 1);
    assert!(matches!(cores.agent.events[..], [Event::Open { .. }]));

    let cores = show_at(EXPIRES * 1000);
    assert_refused(&cores, Refusal::GrantExpired, "grant_expired");
}

#[test]
fn a_clock_that_steps_back_does_not_make_a_grant_valid_again() {
    let mut cores = TwoTunnels::new(Settings::default());
    cores.agent.poll(EXPIRES * 1000);
    cores.grant();
    cores.connect();
    cores.run();
    assert_refused(&cores, Refusal::GrantExpired, "grant_expired");
}

fn other_protocol(grant: Grant) -> Grant {
    let protocol = Protocol::Unknown("TLS_1_3".into());
    Grant { protocol, ..grant }
}

#[test]
fn a_grant_for_a_protocol_the_agent_does_not_support_is_refused_with_its_reason() {
    let payload = broker().sign(&other_protocol(raw_grant()));
    let (first, mut handshake) = first_message(tunnel_key().public(), payload.as_bytes());
    let mut raw = RawClient::open();
    raw.write(&first);

    let reason = Refusal::ProtocolUnsupported;
    assert_eq!(raw.agent.events, [Event::Ended(Error::Refused(reason))]);
    let mut answer = [0; 100];
    let count = handshake.read_message(&raw.client.bytes[2..], &mut answer);
    assert_eq!(&answer[..count.unwrap()], b"\"protocol_unsupported\"");
}

#[test]
fn a_client_sends_nothing_on_a_grant_that_it_cannot_use() {
    for grant in [
        |grant: Grant| broker().sign(&other_protocol(grant)),
        |_: Grant| "no grant at all".into(),
    ] {
        let cores = show(grant);
        assert_eq!(cores.client.events, [Event::Ended(Error::UnusableGrant)]);
        assert_eq!(carried(&cores, End::Client), b"");
        assert_eq!(cores.agent.events, []);
    }
}

#[test]
fn a_stranger_gets_no_reason_though_its_grant_has_expired_and_is_for_another_protocol() {
    let refused = Grant {
        expires: 1,
        ..other_protocol(raw_grant())
    };
    let another_key = Grant {
        client_key: PublicKey([4; 32]),
        ..refused.clone()
    };
    let another_tunnel = Grant {
        tunnel: "tunnel-2".into(),
        ..refused.clone()
    };
    let stranger = Broker::new("key-1", 2);
    for (payload, why) in [
        (
            stranger.sign(&refused),
            Stranger::Grant(Fault::BadSignature),
        ),
        (broker().sign(&another_key), Stranger::AnotherKey),
        (broker().sign(&another_tunnel), Stranger::AnotherTunnel),
    ] {
        let mut raw = RawClient::open();
        raw.write(&raw_first(&payload));
        assert_eq!(raw.agent.events, [Event::Ended(Error::Stranger(why))]);
        assert_eq!(raw.client.bytes, b"");
    }
}

/// The broker, once it signs with another key.
fn new_broker() -> Broker {
    Broker::new("key-2", 2)
}

/// Two cores whose client shows a grant that a new key of the broker's signed.
fn unknown_key() -> TwoTunnels {
    let cores = show(|grant| new_broker().sign(&grant));
    assert_eq!(cores.agent.events, [Event::GrantKeysNeeded]);
    assert_eq!(answers(&cores).len(), 0);
    cores
}

#[test]
fn the_agent_asks_for_fresh_keys_when_a_grant_names_one_it_does_not_know() {
    let mut cores = unknown_key();

    cores.grant_keys(new_broker().keys());
    cores.run();

    let open = [
        Event::GrantKeysNeeded,
        Event::Open {
            peer_version: "1.2.896.0".into(),
        },
    ];
    assert_eq!(cores.agent.events, open);
    cores.write(End::Client, b"hello");
    cores.run();
    assert_eq!(cores.agent.bytes(), b"hello");
}

#[test]
fn the_agent_asks_once_and_closes_silently_if_the_fresh_keys_do_not_have_it() {
    let mut cores = unknown_key();

    cores.grant_keys(broker().keys());
    cores.run();

    let why = Stranger::Grant(Fault::UnknownKey);
    let closed = [Event::GrantKeysNeeded, Event::Ended(Error::Stranger(why))];
    assert_eq!(cores.agent.events, closed);
    assert_eq!(answers(&cores).len(), 0);
}

#[test]
fn the_fresh_keys_check_the_grant_as_the_first_ones_do() {
    let mut cores = unknown_key();
    cores.grant_keys(Broker::new("key-2", 3).keys());
    cores.run();
    let why = Stranger::Grant(Fault::BadSignature);
    assert_eq!(
        cores.agent.events[1..],
        [Event::Ended(Error::Stranger(why))]
    );
    assert_eq!(answers(&cores).len(), 0);

    let mut cores = TwoTunnels::new(Settings::default());
    cores.now = EXPIRES * 1000 - 1;
    let grant = grant(cores.client.tunnel.client_key().unwrap());
    cores.grant_with(&new_broker().sign(&grant));
    cores.connect();
    cores.run();
    cores.now += 1;
    cores.grant_keys(new_broker().keys());
    cores.run();
    let refused = Event::Ended(Error::Refused(Refusal::GrantExpired));
    assert_eq!(cores.client.events, [refused]);
}

#[test]
fn keys_that_do_not_come_in_time_are_a_silent_close() {
    let mut cores = unknown_key();
    assert_eq!(cores.agent.next_call, Some(cores.now + 15_000));

    cores.agent.poll(cores.now + 14_999);
    assert_eq!(cores.agent.events.len(), 1);
    cores.agent.poll(cores.now + 15_000);

    assert_eq!(cores.agent.events[1..], [Event::Ended(Error::TimedOut)]);
    assert_eq!(cores.agent.outgoing.len(), 0);
    assert_eq!(cores.agent.next_call, None);
}

#[test]
fn only_a_key_the_agent_does_not_know_makes_it_ask() {
    let cores = show(|grant| Broker::new("key-1", 2).sign(&grant));
    assert!(!cores.agent.events.contains(&Event::GrantKeysNeeded));
}

#[test]
fn a_channel_that_is_not_open_in_15_seconds_ends() {
    // The connection is not given up meanwhile.
    let mut settings = Settings::default();
    settings.session.answer_timeout = None;
    let mut cores = TwoTunnels::new(settings);
    cores.grant();
    cores.connect();
    // The client's first message never arrives.
    cores.run_over(|end, messages| match end {
        End::Agent => messages,
        End::Client => {
            let first = |message: &Bytes| read(message).payload_type != 1;
            messages.into_iter().filter(first).collect()
        }
    });

    // The client sends its first message again before that, and not after.
    for (end, next, again) in [(End::Client, 500, 1), (End::Agent, 15_000, 0)] {
        let now = cores.now;
        let core = cores.core(end);
        assert_eq!(core.next_call, Some(now + next));
        core.poll(now + 14_400);
        assert_eq!(core.events, []);
        assert_eq!(mem::take(&mut core.outgoing).len(), again);
        core.poll(now + 14_999);
        assert_eq!(mem::take(&mut core.outgoing).len(), again);
        core.poll(now + 15_499);
        assert_eq!(core.events, [Event::Ended(Error::TimedOut)]);
        assert_over(core, now + 15_499);
        assert_eq!(cores.write(end, b"too late"), 0);
    }
}

/// Fails unless nothing more comes out of a core.
#[track_caller]
fn assert_over(core: &mut Core, now: u64) {
    core.events.clear();
    assert_eq!((core.outgoing.len(), core.next_call), (0, None));
    // When it would send again what is not acknowledged, and long after.
    core.poll(now + 500);
    core.poll(now + 60_000);
    core.handle(now, Input::Disconnected);
    core.handle(now, Input::Connected { token: "token" });
    core.poll(now + 120_000);
    assert_eq!((core.outgoing.len(), core.next_call), (0, None));
    assert_eq!(core.events, []);
}

/// What came of a client that shows a good grant as it runs out, where the agent's
/// refusal of it is lost.
fn refusal_lost() -> TwoTunnels {
    refusal_lost_of(None)
}

/// As [`refusal_lost`], with a grant for this protocol where one is named.
fn refusal_lost_of(protocol: Option<Protocol>) -> TwoTunnels {
    let mut cores = TwoTunnels::new(Settings::default());
    cores.now = EXPIRES * 1000;
    match protocol {
        Some(protocol) => _ = cores.grant_of(protocol),
        None => cores.grant(),
    }
    cores.connect();
    cores.run_over(|end, messages| match end {
        End::Client => messages,
        End::Agent => {
            let refusal = |message: &Bytes| read(message).payload_type == 1;
            messages.into_iter().filter(|it| !refusal(it)).collect()
        }
    });
    assert_eq!(cores.client.events, []);
    cores
}

/// The end of an agent's core comes when the client has the refusal, for the driver
/// closes the session then.
#[test]
fn a_refusal_that_is_lost_is_sent_again_before_the_end() {
    let refused = [Event::Ended(Error::Refused(Refusal::GrantExpired))];
    let mut cores = refusal_lost();
    assert_eq!(cores.agent.events, []);
    assert_eq!(cores.agent.next_call, Some(cores.now + 500));

    cores.now += 500;
    cores.agent.poll(cores.now);
    cores.run();
    assert_eq!(cores.client.events, refused);
    assert_eq!(cores.agent.events, refused);
    let now = cores.now;
    assert_over(&mut cores.agent, now);
    assert_over(&mut cores.client, now);
}

/// A person who requires the hybrid key exchange while a client of the first protocol is
/// being refused does not take the refusal's reason from it.
#[test]
fn a_refusal_outlives_a_change_of_the_protocols_its_tunnel_accepts() {
    let refused = [Event::Ended(Error::Refused(Refusal::GrantExpired))];
    let mut cores = refusal_lost_of(Some(Protocol::NoiseIk));
    assert_eq!(cores.agent.events, []);

    cores
        .agent
        .handle(cores.now, Input::Protocols(vec![Protocol::NoiseIkHfs]));
    cores.now += 500;
    cores.agent.poll(cores.now);
    cores.run();

    assert_eq!(cores.client.events, refused);
    assert_eq!(cores.agent.events, refused);
}

#[test]
fn a_refusal_outlives_its_connection() {
    let refused = [Event::Ended(Error::Refused(Refusal::GrantExpired))];
    let mut cores = refusal_lost();
    cores.agent.handle(cores.now, Input::Disconnected);
    assert_eq!(cores.agent.events, [Event::Reconnect]);
    cores.agent.events.clear();

    cores.now += 1_000;
    cores.connect();
    cores.run();
    assert_eq!(cores.client.events, refused);
    assert_eq!(cores.agent.events, refused);
}

#[test]
fn a_client_that_does_not_take_its_refusal_holds_the_end_up_for_15_seconds_at_most() {
    let mut cores = refusal_lost();
    let began = cores.now;
    for _ in 0..100 {
        if cores.agent.events.contains(&Event::Reconnect) {
            cores.agent.events.clear();
            let token = "token";
            cores.agent.handle(cores.now, Input::Connected { token });
        }
        match cores.agent.next_call {
            Some(next) => cores.now = next,
            None => break,
        }
        assert_eq!(cores.agent.events, []);
        cores.agent.poll(cores.now);
    }
    let refused = [Event::Ended(Error::Refused(Refusal::GrantExpired))];
    assert_eq!(cores.agent.events, refused);
    assert_eq!(cores.now, began + 15_000);
    cores.agent.outgoing.clear();
    let now = cores.now;
    assert_over(&mut cores.agent, now);
}

/// A stranger that acknowledges nothing holds nothing up, and is sent nothing more.
#[test]
fn a_silent_close_is_at_once() {
    let mut cores = TwoTunnels::new(Settings::default());
    let grant = grant(cores.client.tunnel.client_key().unwrap());
    cores.grant_with(&new_broker().sign(&Grant {
        tunnel: "tunnel-2".into(),
        ..grant
    }));
    cores.grant_keys(new_broker().keys());
    cores.connect();
    cores.run_over(|end, messages| match end {
        End::Agent => messages,
        End::Client => {
            let acknowledges = |message: &Bytes| read(message).kind == "acknowledge";
            messages
                .into_iter()
                .filter(|it| !acknowledges(it))
                .collect()
        }
    });

    assert_silent_close(&cores, Stranger::AnotherTunnel);
    let now = cores.now;
    assert_over(&mut cores.agent, now);
}

/// What the client's app wrote, as the session layer carried it.
fn carried(cores: &TwoTunnels, from: End) -> Vec<u8> {
    let sent = cores.sent.iter().filter(|(end, _)| *end == from);
    let sent: Vec<_> = sent.map(|(_, message)| message.clone()).collect();
    let stream = stream(&sent).into_iter();
    stream
        .filter(|it| it.payload_type == 1)
        .flat_map(|it| it.payload)
        .collect()
}

#[test]
fn a_first_message_that_is_played_again_is_not_admitted() {
    let mut cores = show(|grant| broker().sign(&grant));
    cores.write(End::Client, b"pay the bill");
    cores.run();
    assert_eq!(cores.agent.bytes(), b"pay the bill");
    let all = carried(&cores, End::Client);
    let first = 2 + usize::from(u16::from_be_bytes([all[0], all[1]]));

    // Whoever plays it holds no key, so it cannot read the answer.
    let mut raw = RawClient::open();
    raw.write(&all[..first]);
    assert_eq!(raw.agent.events, []);
    raw.write(&all[first..]);
    assert_eq!(raw.agent.bytes(), b"");
    assert_eq!(
        raw.agent.events,
        [Event::Ended(Error::Stranger(Stranger::Unconfirmed))]
    );

    let mut raw = RawClient::open();
    raw.write(&all[..first]);
    raw.agent.poll(raw.now + 15_000);
    assert_eq!(raw.agent.events, [Event::Ended(Error::TimedOut)]);
}

#[test]
fn a_client_that_was_admitted_shows_that_it_holds_the_key_before_the_agent_writes() {
    let mut cores = TwoTunnels::new(Settings::default());
    cores.grant();
    cores.connect();
    // What the client sends after its first message does not arrive.
    let mut first = 0;
    cores.run_over(|end, messages| {
        let messages = messages.into_iter();
        let kept = messages.filter(|message| {
            first += usize::from(end == End::Client && read(message).payload_type == 1);
            first <= 1
        });
        kept.collect()
    });

    assert!(matches!(cores.client.events[..], [Event::Open { .. }]));
    assert_eq!(cores.agent.events, []);
    assert_eq!(cores.write(End::Agent, b"too soon"), 0);
}

/// The first message of that client, with a payload.
fn raw_first(payload: &str) -> Vec<u8> {
    first_message(tunnel_key().public(), payload.as_bytes()).0
}

#[test]
fn a_stranger_sees_the_same_whatever_was_wrong() {
    let good = broker().sign(&raw_grant());
    let another_key = PublicKey([4; 32]);
    let mut altered = raw_first(&good);
    altered[100] ^= 1;
    let mut longer = raw_first(&good);
    longer.extend_from_slice(b"and more");
    let first_messages = [
        (framed(b""), Stranger::FirstMessage),
        (framed(b"too short to be one"), Stranger::FirstMessage),
        (framed(&[7; 500]), Stranger::FirstMessage),
        (altered, Stranger::FirstMessage),
        (
            first_message(another_key, good.as_bytes()).0,
            Stranger::FirstMessage,
        ),
        (longer, Stranger::TooSoon),
        (raw_first(""), Stranger::Grant(Fault::Malformed)),
        (
            raw_first("no grant at all"),
            Stranger::Grant(Fault::Malformed),
        ),
        (
            raw_first(&Broker::new("key-1", 2).sign(&raw_grant())),
            Stranger::Grant(Fault::BadSignature),
        ),
        (
            raw_first(&broker().sign(&grant(another_key))),
            Stranger::AnotherKey,
        ),
        (
            raw_first(&broker().sign(&Grant {
                tunnel: "tunnel-2".into(),
                ..raw_grant()
            })),
            Stranger::AnotherTunnel,
        ),
        // A first message of the first protocol, with a grant for the second.
        (
            raw_first(&broker().sign(&Grant {
                protocol: Protocol::NoiseIkHfs,
                ..raw_grant()
            })),
            Stranger::AnotherProtocol,
        ),
    ];
    for (first, why) in first_messages {
        let mut raw = RawClient::open();
        raw.sent.clear();
        raw.write(&first);

        assert_eq!(raw.agent.events, [Event::Ended(Error::Stranger(why))]);
        // The session layer acknowledges the one message, and nothing else is sent.
        let kinds: Vec<_> = raw.sent.iter().map(|it| read(it).kind).collect();
        assert_eq!(kinds, ["acknowledge"], "{why}");
        assert_eq!(raw.client.bytes, b"");
        raw.write(b"anyone there?");
        assert_eq!(raw.sent.len(), 1);
        assert_eq!(raw.agent.next_call, None);
    }
}

#[test]
fn a_client_that_does_not_wait_for_its_answer_gets_a_silent_close() {
    for more in [&b"."[..], &framed(b"a whole message")] {
        let mut raw = RawClient::open();
        raw.write(&raw_first(&new_broker().sign(&raw_grant())));
        assert_eq!(raw.agent.events, [Event::GrantKeysNeeded]);

        raw.write(more);

        let closed = Event::Ended(Error::Stranger(Stranger::TooSoon));
        assert_eq!(raw.agent.events[1..], [closed]);
        raw.sent.clear();
        let keys = Input::GrantKeys(new_broker().keys());
        raw.agent.handle(raw.now, keys);
        raw.run();
        assert_eq!(raw.sent.len(), 0);
    }
}

#[test]
fn an_agent_that_speaks_before_it_was_asked_ends_the_clients_channel() {
    let mut cores = TwoTunnels::new(Settings::default());
    let mut agent = two_cores::Core::new(
        two_cores::agent_role(),
        session::Settings::default(),
        random(4),
    );
    let (now, token) = (cores.now, "token");
    agent.handle(now, session::Input::Connected { token });
    cores.client.handle(now, Input::Connected { token });
    for turn in 0..4 {
        if turn == 3 {
            agent.handle(now, session::Input::Write(&framed(b"hello")));
        }
        for message in mem::take(&mut agent.outgoing) {
            cores.client.handle(now, Input::Message(message));
        }
        for message in mem::take(&mut cores.client.outgoing) {
            agent.handle(now, session::Input::Message(message));
        }
    }
    assert_eq!(cores.client.events, [Event::Ended(Error::Unreadable)]);
}

#[test]
fn a_grant_too_long_for_a_first_message_is_one_the_client_cannot_use() {
    let cores = show(|grant| {
        let service = "m".repeat(60_000);
        broker().sign(&Grant { service, ..grant })
    });
    assert_eq!(cores.client.events, [Event::Ended(Error::UnusableGrant)]);
    assert_eq!(carried(&cores, End::Client), b"");
}

#[test]
fn the_clients_key_is_the_same_for_as_long_as_the_session_lives() {
    let mut cores = TwoTunnels::new(Settings::default());
    let key = cores.client.tunnel.client_key();
    cores.grant();
    cores.connect();
    cores.run();
    assert!(key.is_some());
    assert_eq!(cores.client.tunnel.client_key(), key);
    assert_eq!(cores.agent.tunnel.client_key(), None);
}

#[test]
fn a_plain_session_gets_a_silent_close() {
    let mut raw = RawClient::open();
    raw.sent.clear();
    raw.write(b"GET / HTTP/1.1\r\n\r\n");
    raw.agent.poll(raw.now + 15_000);

    assert_eq!(raw.agent.events, [Event::Ended(Error::TimedOut)]);
    assert_eq!(raw.agent.bytes(), b"");
    assert_eq!(stream(&raw.sent), []);
}

#[test]
fn an_answer_that_is_not_the_tunnels_ends_the_clients_channel() {
    let mut cores = TwoTunnels::new(Settings::default());
    cores.grant();
    cores.connect();
    cores.run_over(|end, messages| {
        let alter = |message: Bytes| match read(&message) {
            it if end == End::Agent && it.payload_type == 1 => {
                let mut answer = it.payload.to_vec();
                *answer.last_mut().unwrap() ^= 1;
                with_payload(&message, &answer)
            }
            _ => message,
        };
        messages.into_iter().map(alter).collect()
    });

    assert_eq!(cores.client.events, [Event::Ended(Error::Unreadable)]);
    assert_eq!(cores.write(End::Client, b"secret"), 0);
    assert_eq!(cores.agent.events, []);
}

#[test]
fn bytes_that_were_altered_or_put_in_end_the_channel_and_are_not_delivered() {
    for end in [End::Client, End::Agent] {
        for put_in in [false, true] {
            let mut cores = TwoTunnels::open(Settings::default());
            cores.write(end, b"pay 1");
            cores.run_over(|from, messages| {
                let change = |message: Bytes| match read(&message) {
                    it if from == end && it.payload_type == 1 => {
                        let mut bytes = it.payload.to_vec();
                        match put_in {
                            false => bytes[4] ^= 1,
                            true => bytes = framed(b"not encrypted"),
                        }
                        with_payload(&message, &bytes)
                    }
                    _ => message,
                };
                messages.into_iter().map(change).collect()
            });

            let other = match end {
                End::Client => cores.core(End::Agent),
                End::Agent => cores.core(End::Client),
            };
            assert_eq!(other.bytes(), b"");
            assert_eq!(other.events.last(), Some(&Event::Ended(Error::Unreadable)));
        }
    }
}

#[test]
fn a_client_makes_a_fresh_key_for_each_session_from_the_cores_random_source() {
    let key = |random| {
        let tunnel = Tunnel::new(client_role(), Settings::default(), random);
        tunnel.client_key().unwrap()
    };
    assert_ne!(key(random(1)), key(random(2)));

    // One source, in two sessions.
    let source = Rc::new(RefCell::new(random(1)));
    let shared = || -> Random {
        let source = source.clone();
        Box::new(move |bytes| source.borrow_mut()(bytes))
    };
    assert_ne!(key(shared()), key(shared()));

    // All of it comes from there: a source that repeats itself repeats the key.
    assert_eq!(key(random(1)), key(random(1)));
}

/// The first message of the channel that an end carried, with its length before it.
fn first_of(carried: &[u8]) -> Vec<u8> {
    let length = u16::from_be_bytes([carried[0], carried[1]]);
    carried[..2 + usize::from(length)].to_vec()
}

#[test]
fn a_handshake_takes_its_randomness_from_its_cores_source_and_nowhere_else() {
    for protocol in [Protocol::NoiseIk, Protocol::NoiseIkHfs] {
        // What each end carried, with sources so seeded: the handshake's message first.
        let carried_with = |client, agent| {
            let mut cores = TwoTunnels::of(
                Core::new(client_role(), Settings::default(), random(client)),
                Core::new(agent_role(), Settings::default(), random(agent)),
            );
            cores.grant_of(protocol.clone());
            cores.connect();
            cores.run();
            assert!(matches!(cores.agent.events[..], [Event::Open { .. }]));
            [End::Client, End::Agent].map(|end| carried(&cores, end))
        };
        let carried = carried_with(1, 2);

        // Sources that repeat themselves repeat all of it.
        assert_eq!(carried_with(1, 2), carried, "{protocol:?}");
        // Each end's message of the handshake comes from its own.
        let [first, answer] = carried.map(|it| first_of(&it));
        let [same_first, other_answer] = carried_with(1, 5).map(|it| first_of(&it));
        assert_eq!(same_first, first, "{protocol:?}");
        assert_ne!(other_answer, answer, "{protocol:?}");
        let [other_first, _] = carried_with(5, 2).map(|it| first_of(&it));
        assert_ne!(other_first, first, "{protocol:?}");
    }
}

/// A source of randomness, and how many bytes each draw from it took.
fn noted(seed: u64) -> (Random, Rc<RefCell<Vec<usize>>>) {
    let draws = Rc::new(RefCell::new(Vec::new()));
    let (mut source, noted) = (random(seed), draws.clone());
    let random: Random = Box::new(move |bytes: &mut [u8]| {
        noted.borrow_mut().push(bytes.len());
        source(bytes);
    });
    (random, draws)
}

#[test]
fn a_handshake_draws_once_at_each_end_what_its_encryption_protocol_takes() {
    // At the client and at the agent: an ephemeral key each, and in the second protocol the
    // seed of the client's ML-KEM key and what the agent's encapsulation takes (spec #310,
    // decision 4).
    for (protocol, client, agent) in [(Protocol::NoiseIk, 32, 32), (Protocol::NoiseIkHfs, 96, 64)] {
        let (client_source, client_draws) = noted(1);
        let (agent_source, agent_draws) = noted(2);
        let mut cores = TwoTunnels::of(
            Core::new(client_role(), Settings::default(), client_source),
            Core::new(agent_role(), Settings::default(), agent_source),
        );
        // Neither end has drawn for a handshake before its protocol is known, though the
        // session is open.
        cores.connect();
        cores.run();
        let [client_before, agent_before] = [&client_draws, &agent_draws].map(|it| it.take());

        cores.grant_of(protocol.clone());
        cores.run();
        assert!(matches!(cores.agent.events[..], [Event::Open { .. }]));
        // Beside that, the session layer draws 16 bytes for the id of each message, and the
        // client 32 for its key as its core is made.
        let others = |count: &usize| *count != 16;
        let drawn = |draws: Vec<usize>| draws.into_iter().filter(others).collect::<Vec<_>>();
        assert_eq!(drawn(client_before), [32], "{protocol:?}");
        assert_eq!(drawn(agent_before), [0; 0], "{protocol:?}");
        assert_eq!(drawn(client_draws.take()), [client], "{protocol:?}");
        assert_eq!(drawn(agent_draws.take()), [agent], "{protocol:?}");
    }
}

#[test]
fn a_handshakes_messages_are_their_payload_and_what_the_encryption_protocol_adds() {
    // Beside its payload, each with its length before it: in the client's message, and in
    // the agent's answer, which has none (spec #310, decision 5).
    for (protocol, first_beside, answer_beside) in [
        (Protocol::NoiseIk, 96, 48),
        (Protocol::NoiseIkHfs, 1296, 1152),
    ] {
        let mut cores = TwoTunnels::new(Settings::default());
        let grant = cores.grant_of(protocol.clone());
        cores.connect();
        cores.run();
        let events = &cores.client.events;
        assert!(matches!(events[..], [Event::Open { .. }]), "{events:?}");

        let [first, answer] = [End::Client, End::Agent].map(|end| first_of(&carried(&cores, end)));
        assert_eq!(first.len(), 2 + grant.len() + first_beside, "{protocol:?}");
        assert_eq!(answer.len(), 2 + answer_beside, "{protocol:?}");
    }
}

#[test]
fn no_setting_sends_bytes_unencrypted() {
    // A setting that is added has to be added here.
    let Settings {
        session: _,
        handshake_timeout: _,
        ping_in_use: _,
        ping_idle: _,
        away: _,
        grace: _,
    } = Settings::default();

    let mut cores = TwoTunnels::new(Settings::default());
    for end in [End::Client, End::Agent] {
        assert_eq!(cores.write(end, b"too soon"), 0);
    }
    cores.connect();
    cores.run();
    // The session is open, and the channel is not.
    for end in [End::Client, End::Agent] {
        assert_eq!(cores.write(end, b"too soon"), 0);
    }
    cores.run();
    assert!(!cores.appears(b"too soon"));
    cores.grant();
    cores.run();
    assert_eq!(cores.write(End::Client, b"in time"), 7);
    cores.run();
    assert_eq!(cores.agent.bytes(), b"in time");
    assert!(!cores.appears(b"in time"));
}

#[test]
fn the_public_half_of_a_key_is_that_of_rfc_7748() {
    let hex = |hex: &str| -> [u8; 32] {
        let bytes = data_encoding::HEXLOWER.decode(hex.as_bytes()).unwrap();
        bytes.try_into().unwrap()
    };
    let private = hex("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a");
    let public = hex("8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a");
    assert_eq!(SecretKey::new(private).public(), PublicKey(public));
    let printed = format!("{:?}", SecretKey::new(private));
    assert_eq!(printed, "SecretKey");
}

#[test]
fn the_first_frame_of_a_connection_has_the_id_that_a_driver_asks_for_the_channel_with() {
    let mut tunnel = Tunnel::new(agent_role(), Settings::default(), random(2));
    let token = "token";
    let now = time(START);
    tunnel.handle(now, Input::Connected { token });

    let Output::Send(Frame::Text(open)) = tunnel.poll(now) else {
        panic!("no frame opens it");
    };

    let open: Value = serde_json::from_str(&open).unwrap();
    assert_eq!(open["ClientId"], tunnel.client_id());
}
