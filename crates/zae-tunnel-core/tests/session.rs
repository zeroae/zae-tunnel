//! A plain session between two cores joined in memory.

mod two_cores;

use std::{num::NonZeroU16, time::Duration};

use bytes::Bytes;
use two_cores::{End, TwoCores, forge, payload, read, stream};
use zae_tunnel_core::{
    UnixMillis, WrongClock,
    session::{Error, Event, Input, Settings},
};

#[test]
fn two_cores_complete_the_handshake_and_carry_bytes_both_ways_in_order() {
    let mut cores = TwoCores::new(Settings::default());

    cores.connect();
    cores.run();
    for bytes in ["one, ", "two, ", "three"] {
        cores.write(End::Client, bytes.as_bytes());
        cores.write(End::Agent, bytes.to_uppercase().as_bytes());
        cores.run();
    }

    let open = |version: &str| Event::Open {
        peer_version: version.into(),
    };
    assert_eq!(cores.client.events, [open("3.3.5828.0")]);
    assert_eq!(cores.agent.events, [open("1.2.896.0")]);
    assert_eq!(cores.agent.bytes, b"one, two, three");
    assert_eq!(cores.client.bytes, b"ONE, TWO, THREE");
}

/// The lengths of the messages that carry a write of 3,000 bytes.
fn lengths(settings: Settings) -> Vec<usize> {
    let mut cores = TwoCores::open(settings);
    cores.write(End::Client, &payload(3000));
    let sent = stream(&cores.client.outgoing);
    cores.run();
    assert_eq!(cores.agent.bytes, payload(3000));
    sent.iter().map(|message| message.payload.len()).collect()
}

#[test]
fn a_message_carries_1024_bytes_in_a_plain_session() {
    assert_eq!(lengths(Settings::default()), [1024, 1024, 952]);
}

#[test]
fn the_message_size_is_a_setting() {
    let message_size = NonZeroU16::new(2000).unwrap();
    let settings = Settings {
        message_size,
        ..Settings::default()
    };
    assert_eq!(lengths(settings), [2000, 1000]);
}

#[test]
fn messages_that_arrive_in_another_order_are_delivered_in_order() {
    let mut cores = TwoCores::open(Settings::default());
    for end in [End::Client, End::Agent] {
        cores.write(end, &payload(5000));
    }

    cores.run_over(|_, messages| messages.into_iter().rev().collect());

    assert_eq!(cores.agent.bytes, payload(5000));
    assert_eq!(cores.client.bytes, payload(5000));
}

#[test]
fn a_message_that_arrives_early_is_acknowledged_when_it_arrives() {
    let mut cores = TwoCores::open(Settings::default());
    cores.write(End::Client, b"one");
    cores.write(End::Client, b"two");
    let [one, two] = &std::mem::take(&mut cores.client.outgoing)[..] else {
        panic!("two messages");
    };

    cores.agent.handle(cores.now, Input::Message(two.clone()));
    assert_eq!(acknowledged(&cores.agent.outgoing), [2]);
    assert_eq!(cores.agent.bytes, b"");

    cores.agent.handle(cores.now, Input::Message(one.clone()));
    assert_eq!(acknowledged(&cores.agent.outgoing), [2, 1]);
    assert_eq!(cores.agent.bytes, b"onetwo");
}

#[test]
fn a_message_that_arrives_again_is_acknowledged_again_and_delivered_once() {
    let mut cores = TwoCores::open(Settings::default());
    cores.write(End::Client, b"once");
    let message = cores.client.outgoing.remove(0);

    for _ in 0..2 {
        cores
            .agent
            .handle(cores.now, Input::Message(message.clone()));
    }

    assert_eq!(acknowledged(&cores.agent.outgoing), [1, 1]);
    assert_eq!(cores.agent.bytes, b"once");
}

/// The numbers of the messages that some acknowledge.
fn acknowledged(messages: &[Bytes]) -> Vec<i64> {
    let acknowledged = messages.iter().map(read).map(|message| {
        assert_eq!(message.kind, "acknowledge");
        let text = str::from_utf8(&message.payload).unwrap().to_owned();
        let (_, rest) = text
            .split_once("\"AcknowledgedMessageSequenceNumber\":")
            .unwrap();
        rest.split(',').next().unwrap().parse().unwrap()
    });
    acknowledged.collect()
}

#[test]
fn no_more_than_10000_messages_are_kept_before_their_turn() {
    let mut cores = TwoCores::open(Settings::default());
    cores.write(End::Client, b".");
    let first = cores.client.outgoing.remove(0);

    for sequence in 2..10_003 {
        let message = forge(&first, sequence, b".");
        cores.agent.handle(cores.now, Input::Message(message));
    }
    // The handshake's response was message 0, and message 1 is the first byte.
    let kept: Vec<i64> = (2..10_002).collect();
    assert_eq!(acknowledged(&cores.agent.outgoing), kept);

    // The one whose turn it is has room.
    cores.agent.handle(cores.now, Input::Message(first));
    assert_eq!(cores.agent.bytes, [b'.'; 10_001]);
}

#[test]
fn a_write_before_the_handshake_is_complete_is_not_taken() {
    let mut cores = TwoCores::new(Settings::default());
    cores.connect();

    for end in [End::Client, End::Agent] {
        assert_eq!(cores.write(end, b"too soon"), 0);
    }

    cores.run();
    assert_eq!(cores.agent.bytes, b"");
    assert_eq!(cores.client.bytes, b"");
}

const HOUR: u64 = 60 * 60 * 1000;

#[test]
fn a_time_of_zero_is_refused() {
    assert_eq!(UnixMillis::new(0), None);
    assert_eq!(UnixMillis::new(1).map(UnixMillis::get), Some(1));
}

/// What a binding takes of its clock: a clock that reads 1970, or any time before the
/// earliest that a clock that is right reads, is wrong, as one that a missing battery
/// reset is (#243).
#[test]
fn a_clock_that_reads_before_the_earliest_time_is_refused() {
    let earliest = UnixMillis::EARLIEST.get();
    for wrong in [0, 1, earliest - 1] {
        assert_eq!(UnixMillis::of_clock(wrong), None, "{wrong}");
    }
    for right in [earliest, earliest + HOUR] {
        assert_eq!(
            UnixMillis::of_clock(right).map(UnixMillis::get),
            Some(right)
        );
    }
}

/// A clock that a binding refuses is named, with what it read and the earliest time that
/// a clock that is right reads, in the one message every binding gives (#243).
#[test]
fn a_wrong_clock_is_named_with_what_it_read_and_the_earliest_time() {
    let wrong = WrongClock::new("Date.now", 0);
    assert_eq!(
        wrong.to_string(),
        format!(
            "Date.now reads 0, before {} ms since 1970, 2026-12-01, the earliest time that a \
             clock that is right reads: set it right",
            UnixMillis::EARLIEST.get()
        )
    );
}

#[test]
fn a_handshake_that_is_not_complete_in_15_seconds_ends_the_session() {
    let mut cores = TwoCores::new(Settings::default());
    let start = cores.now;
    for end in [End::Client, End::Agent] {
        cores.core(end).poll(start - HOUR);
        assert_eq!(cores.core(end).next_call, None);
    }

    cores.connect();

    for end in [End::Client, End::Agent] {
        let core = cores.core(end);
        core.poll(start + 14_999);
        assert_eq!(core.next_call, Some(start + 15_000));
        assert_eq!(core.events, []);
        core.poll(start + 15_000);
        assert_eq!(core.events, [Event::Ended(Error::HandshakeTimedOut)]);
        assert_eq!(core.next_call, None);
    }
}

#[test]
fn the_handshakes_time_is_a_setting() {
    let mut cores = TwoCores::new(Settings {
        handshake_timeout: Duration::from_secs(60),
        ..Settings::default()
    });

    cores.connect();

    // The agent has its request to send again before that.
    assert_eq!(cores.client.next_call, Some(cores.now + 60_000));
}

#[test]
fn a_core_with_nothing_to_wait_for_asks_for_no_call() {
    let mut cores = TwoCores::open(Settings::default());

    for end in [End::Client, End::Agent] {
        let later = cores.now + 24 * HOUR;
        cores.core(end).poll(later);
        assert_eq!(cores.core(end).next_call, None);
        assert_eq!(cores.core(end).events, []);
    }
}

#[test]
fn a_step_backwards_is_no_time_passed() {
    let mut cores = TwoCores::new(Settings::default());
    cores.connect();
    let start = cores.now;
    let client = &mut cores.client;
    client.poll(start + 10_000);

    let back = start - HOUR;
    client.poll(back);
    assert_eq!(client.next_call, Some(back + 5_000));
    client.poll(back + 4_999);
    assert_eq!(client.events, []);
    client.poll(back + 5_000);

    assert_eq!(client.events, [Event::Ended(Error::HandshakeTimedOut)]);
}

#[test]
fn a_message_made_after_a_step_backwards_is_not_dated_before_the_step() {
    let mut cores = TwoCores::open(Settings::default());
    let start = cores.now;
    let mut date = |now| {
        cores.now = now;
        cores.write(End::Client, b"a byte or two");
        read(&cores.client.outgoing.pop().unwrap()).date
    };

    assert_eq!(date(start), start);
    assert_eq!(date(start - HOUR), start);
    assert_eq!(date(start - HOUR + 1), start);
    assert_eq!(date(start + 1), start + 1);
}

#[test]
fn a_session_that_has_ended_takes_nothing_and_sends_nothing() {
    let mut cores = TwoCores::open(Settings::default());
    let mut ended = TwoCores::new(Settings::default());
    ended.connect();
    ended.now += 15_000;
    cores.write(End::Client, b"a message");
    let message = cores.client.outgoing.remove(0);
    for end in [End::Client, End::Agent] {
        let now = ended.now;
        let core = ended.core(end);
        core.poll(now);
        core.outgoing.clear();
        core.texts.clear();
        core.events.clear();

        assert_eq!(core.handle(now, Input::Write(b"bytes")), 0);
        core.handle(now, Input::Message(message.clone()));
        core.handle(now, Input::Connected { token: "token" });
        core.poll(now + HOUR);

        assert_eq!((core.outgoing.len(), core.texts.len()), (0, 0));
        assert_eq!((&core.events[..], core.next_call), (&[][..], None));
    }
}

#[test]
fn a_core_that_connects_again_does_not_begin_again() {
    let mut cores = TwoCores::open(Settings::default());

    cores.connect();

    for end in [End::Client, End::Agent] {
        let core = cores.core(end);
        assert_eq!(core.outgoing.len(), 0);
        let [first, second] = &core.texts[..] else {
            panic!("{:?}", core.texts);
        };
        let client_id = core.session.client_id();
        assert!(first.contains(&client_id) && second.contains(&client_id));
    }
}
