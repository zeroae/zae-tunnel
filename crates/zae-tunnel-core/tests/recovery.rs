//! What a session does about messages that are lost, come twice or come late,
//! about connections that end, and about an end that cannot keep up.

mod two_cores;

use std::{fmt::Display, num::NonZeroU16};

use bytes::Bytes;
use two_cores::{End, Random, TwoCores, forge, random, read, stream, time};
use zae_tunnel_core::{
    UnixMillis,
    session::{Error, Event, Frame, Input, Output, Session, Settings},
};

const ENDS: [End; 2] = [End::Client, End::Agent];

fn other(end: End) -> End {
    match end {
        End::Client => End::Agent,
        End::Agent => End::Client,
    }
}

/// The numbers of the messages of its stream that a core sent.
fn sent(cores: &mut TwoCores, end: End) -> Vec<i64> {
    let messages = stream(&cores.core(end).outgoing);
    messages.iter().map(|message| message.sequence).collect()
}

/// The messages that a core sent are lost.
fn lose(cores: &mut TwoCores, end: End) -> Vec<i64> {
    let lost = sent(cores, end);
    cores.core(end).outgoing.clear();
    lost
}

/// How long it is until a core wants to be called.
fn next_call(cores: &mut TwoCores, end: End) -> Option<u64> {
    let now = cores.now;
    cores.core(end).next_call.map(|time| time - now)
}

#[test]
fn a_message_is_sent_again_when_it_was_not_acknowledged_for_500_ms_and_not_sooner() {
    for end in ENDS {
        let mut cores = TwoCores::open(Settings::default());
        cores.write(end, b"lost twice");
        let lost = lose(&mut cores, end);

        for _ in 0..2 {
            assert_eq!(next_call(&mut cores, end), Some(500));
            cores.wait(499);
            assert!(sent(&mut cores, end).is_empty());
            assert_eq!(next_call(&mut cores, end), Some(1));
            cores.wait(1);
            assert_eq!(lose(&mut cores, end), lost);
        }

        cores.wait(500);
        cores.run();
        assert_eq!(cores.core(other(end)).bytes, b"lost twice");
        cores.wait(10_000);
        assert!(sent(&mut cores, end).is_empty());
        assert_eq!(next_call(&mut cores, end), None);
    }
}

/// Bytes that differ from place to place.
fn payload(length: usize) -> Vec<u8> {
    (0..length)
        .map(|at| (at / 251 * 31 + at / 7 + at) as u8)
        .collect()
}

#[test]
fn a_write_takes_what_fits_in_the_window_and_an_event_says_when_it_takes_more() {
    for end in ENDS {
        for (message_size, messages) in [(1024, 1024), (16 * 1024, 64)] {
            let mut cores = TwoCores::open(Settings {
                message_size: NonZeroU16::new(message_size).unwrap(),
                ..Settings::default()
            });
            let size = usize::from(message_size);
            let bytes = payload(3 << 20);

            assert_eq!(cores.write(end, &bytes), 1 << 20);
            assert_eq!(cores.write(end, &bytes[1 << 20..]), 0);
            assert_eq!(sent(&mut cores, end).len(), messages);
            assert_eq!(cores.core(end).events, []);

            // Room for one message, and not for a part of the next.
            let second = cores.core(end).outgoing.split_off(1);
            cores.run();
            assert_eq!(cores.core(end).events, [Event::Writable]);
            assert_eq!(cores.write(end, &bytes[1 << 20..]), size);
            cores.core(end).outgoing.splice(..0, second);
            cores.run();

            let written = (1 << 20) + size;
            assert_eq!(cores.core(other(end)).bytes, bytes[..written]);
            let writable = [Event::Writable, Event::Writable];
            assert_eq!(cores.core(end).events, writable);
            assert_eq!(cores.write(end, b"it all fits"), 11);
            cores.run();
            assert_eq!(cores.core(end).events, writable);
        }
    }
}

/// A core's messages arrive, and the acknowledgement of one of them is lost.
fn run_but_for_the_acknowledgement(cores: &mut TwoCores, from: End, sequence: i64) {
    let cut = format!("\"AcknowledgedMessageSequenceNumber\":{sequence},");
    cores.run_over(|by, messages| {
        let lost = |message: &Bytes| {
            by != from && message.windows(cut.len()).any(|at| at == cut.as_bytes())
        };
        messages
            .into_iter()
            .filter(|message| !lost(message))
            .collect()
    });
}

#[test]
fn the_window_is_counted_from_the_highest_acknowledged_number() {
    for end in ENDS {
        let mut cores = TwoCores::open(Settings::default());
        let bytes = payload(1 << 20);
        assert_eq!(cores.write(end, &bytes), 1 << 20);
        let first = sent(&mut cores, end)[0];

        // All but the first are acknowledged, which the first leaves as it is.
        run_but_for_the_acknowledgement(&mut cores, end, first);

        assert_eq!(cores.write(end, &bytes), 1 << 20);
        assert_eq!(lose(&mut cores, end).len(), 1024);
        // None of these is acknowledged.
        assert_eq!(cores.write(end, b"more"), 0);
    }
}

/// The messages that a core put out, one of them of its stream, are taken.
fn take_message(cores: &mut TwoCores, end: End) -> Bytes {
    let mut messages = std::mem::take(&mut cores.core(end).outgoing);
    assert_eq!(messages.len(), 1);
    messages.remove(0)
}

#[test]
fn no_more_than_16_mib_are_kept_before_their_turn() {
    for end in ENDS {
        for size in [1024, 16 * 1024, 65_000] {
            let mut cores = TwoCores::open(Settings::default());
            cores.write(other(end), b"the first");
            let first = take_message(&mut cores, other(end));
            let (now, next) = (cores.now, sequence(&first) + 1);
            let piece = payload(size);
            let core = cores.core(end);

            for sequence in next..next + 10_000 {
                let early = forge(&first, sequence, &piece);
                core.handle(now, Input::Message(early));
            }
            // What is kept is acknowledged, and nothing else is.
            let kept = core.outgoing.len() * (size + 120);
            assert!(kept <= 16 << 20, "{size}: {kept} bytes");
            assert!(core.outgoing.len() == 10_000 || kept > 15 << 20);
            let kept = core.outgoing.len();

            // The one whose turn it is has room.
            core.handle(now, Input::Message(first));
            assert_eq!(core.bytes.len(), 9 + kept * size);
        }
    }
}

fn sequence(message: &Bytes) -> i64 {
    read(message).sequence
}

/// Writes what is left of some bytes, as much as is taken.
fn write_on(cores: &mut TwoCores, end: End, bytes: &mut &[u8]) {
    let taken = cores.write(end, bytes);
    *bytes = &bytes[taken..];
}

/// Writes on as messages move and time passes, for at most this many times 500 ms.
fn write_for(cores: &mut TwoCores, end: End, bytes: &mut &[u8], rounds: usize) {
    for _ in 0..rounds {
        // No more than the window goes at once.
        for _ in 0..64 {
            write_on(cores, end, bytes);
            cores.run();
        }
        cores.wait(500);
        cores.run();
    }
}

#[test]
fn an_end_that_does_not_read_stops_the_other_end_until_it_reads_on() {
    for end in ENDS {
        let mut cores = TwoCores::open(Settings::default());
        let bytes = payload(8 << 20);
        let mut left = &bytes[..];
        let now = cores.now;
        cores.core(other(end)).handle(now, Input::Reading(false));

        write_for(&mut cores, end, &mut left, 10);

        // A window is on its way, and no more than that waits to be read.
        let taken = bytes.len() - left.len();
        assert!((1 << 20..=2 << 20).contains(&taken), "{taken} bytes");
        assert_eq!(cores.core(other(end)).bytes, b"");

        let now = cores.now;
        cores.core(other(end)).handle(now, Input::Reading(true));
        write_for(&mut cores, end, &mut left, 10);
        assert_eq!(left, b"");
        assert!(cores.core(other(end)).bytes == bytes);
    }
}

#[test]
fn an_end_that_does_not_read_still_hears_what_the_other_acknowledges() {
    for end in ENDS {
        let mut cores = TwoCores::open(Settings::default());
        let now = cores.now;
        cores.core(end).handle(now, Input::Reading(false));
        let bytes = payload(4 << 20);
        let mut left = &bytes[..];

        write_for(&mut cores, end, &mut left, 1);

        assert_eq!(left, b"");
        assert!(cores.core(other(end)).bytes == bytes);
    }
}

/// A message of AWS's service, which has no payload. Any message does for the rest
/// of its header.
fn service(like: &Bytes, kind: &str) -> Bytes {
    let mut message = forge(like, 0, b"").to_vec();
    message[4..36].copy_from_slice(format!("{kind:32}").as_bytes());
    message[112..116].fill(0);
    message.into()
}

/// Two cores of which one has sent a message that is lost, and was told to pause.
fn paused(end: End) -> (TwoCores, Bytes) {
    let mut cores = TwoCores::open(Settings::default());
    assert_eq!(cores.write(end, b"before, "), 8);
    let lost = take_message(&mut cores, end);
    let now = cores.now;
    let pause = service(&lost, "pause_publication");
    cores.core(end).handle(now, Input::Message(pause));
    (cores, lost)
}

#[test]
fn an_end_that_is_paused_sends_nothing_until_publication_starts() {
    for end in ENDS {
        let (mut cores, lost) = paused(end);
        assert_eq!(next_call(&mut cores, end), None);

        // What is written is kept.
        assert_eq!(cores.write(end, b"meanwhile"), 9);
        cores.wait(60 * 60 * 1000);
        assert!(sent(&mut cores, end).is_empty());

        let now = cores.now;
        let start = service(&lost, "start_publication");
        cores.core(end).handle(now, Input::Message(start));
        let next = sequence(&lost) + 1;
        assert_eq!(sent(&mut cores, end), [next - 1, next]);
        cores.run();
        assert_eq!(cores.core(other(end)).bytes, b"before, meanwhile");
    }
}

#[test]
fn an_end_that_is_paused_takes_a_window_and_no_more() {
    for end in ENDS {
        let (mut cores, lost) = paused(end);
        let bytes = payload(2 << 20);

        let taken = cores.write(end, &bytes);

        // The message that was lost is one of the window's 1,024.
        assert_eq!(taken, 1023 * 1024);
        let now = cores.now;
        let start = service(&lost, "start_publication");
        cores.core(end).handle(now, Input::Message(start));
        assert_eq!(sent(&mut cores, end).len(), 1023);
    }
}

/// What AWS's agent takes as the end of a pause, beside `start_publication`: a
/// message of the other end's stream, an acknowledgement, and a connection.
#[test]
fn a_pause_ends_when_the_other_end_is_heard_or_a_connection_opens() {
    for end in ENDS {
        for heard in ["a message", "an acknowledgement", "a connection"] {
            let (mut cores, lost) = paused(end);
            let sent_before = sequence(&lost);
            assert_eq!(cores.write(end, b"after"), 5);
            assert!(sent(&mut cores, end).is_empty());
            let now = cores.now;

            match heard {
                "a message" => {
                    cores.write(other(end), b"heard");
                    let message = take_message(&mut cores, other(end));
                    cores.core(end).handle(now, Input::Message(message));
                }
                "an acknowledgement" => {
                    cores.core(other(end)).handle(now, Input::Message(lost));
                    let message = take_message(&mut cores, other(end));
                    cores.core(end).handle(now, Input::Message(message));
                }
                _ => {
                    let token = "token";
                    cores.core(end).handle(now, Input::Connected { token });
                }
            }

            assert_eq!(sent(&mut cores, end), [sent_before + 1], "{heard}");
        }
    }
}

/// What a core's driver sends, taken from it directly.
fn take_frames(cores: &mut TwoCores, end: End) -> Vec<Frame> {
    let now = time(cores.now);
    let session = &mut cores.core(end).session;
    let mut frames = Vec::new();
    for _ in 0..1000 {
        match session.poll(now) {
            Output::Send(frame) => frames.push(frame),
            Output::Event(_) => {}
            Output::Wait(_) => return frames,
        }
    }
    panic!("it goes on sending");
}

#[test]
fn a_connection_begins_with_the_frame_that_opens_the_channel() {
    for end in ENDS {
        let mut cores = TwoCores::open(Settings::default());
        cores.write(other(end), b"a message to acknowledge");
        let message = take_message(&mut cores, other(end));
        let now = time(cores.now);
        let session = &mut cores.core(end).session;

        // The connection was lost before its driver took what there was to send.
        session.handle(now, Input::Message(message));
        session.handle(now, Input::Write(b"a message"));
        session.handle(now, Input::Connected { token: "a token" });

        let frames = take_frames(&mut cores, end);
        let Frame::Text(open) = &frames[0] else {
            panic!("{frames:?}");
        };
        assert!(open.contains(r#""TokenValue":"a token""#));
        // The write, which no connection carried, and no acknowledgement from before.
        assert_eq!(frames.len(), 2);
    }
}

/// The numbers of the messages of a handshake among those a core sent.
fn handshakes(cores: &mut TwoCores, end: End) -> usize {
    let messages = stream(&cores.core(end).outgoing);
    let handshake = messages.iter().filter(|message| message.payload_type != 1);
    handshake.count()
}

#[test]
fn a_transfer_that_is_cut_in_the_middle_completes_after_each_reconnect() {
    let mut cores = TwoCores::open(Settings::default());
    let bytes = ENDS.map(|end| payload((end as usize + 4) << 20));
    let mut left = bytes.each_ref().map(|bytes| &bytes[..]);

    // Cuts from shorter than a resend to longer than AWS's client tries for.
    for cut in [10, 499, 2_000, 60_000, 3_600_000] {
        for (end, left) in ENDS.into_iter().zip(&mut left) {
            write_on(&mut cores, end, left);
        }
        // Some of what is on its way arrives, and some of the answers to it.
        let mut arrive = [300, 200, 100];
        cores.run_over(|_, messages| {
            let room = arrive.iter_mut().find(|room| **room > 0);
            let count = room.map_or(0, std::mem::take);
            messages.into_iter().take(count).collect()
        });
        for _ in 0..5 {
            cores.wait(cut / 5);
            for end in ENDS {
                lose(&mut cores, end);
            }
        }

        cores.connect();
        for end in ENDS {
            assert_eq!(handshakes(&mut cores, end), 0);
        }
        for _ in 0..10 {
            cores.run();
            cores.wait(100);
        }
    }

    for _ in 0..20 {
        for (end, left) in ENDS.into_iter().zip(&mut left) {
            write_on(&mut cores, end, left);
        }
        cores.run();
        cores.wait(100);
    }
    assert_eq!(left, [b"", b""]);
    for (end, bytes) in ENDS.into_iter().zip(bytes) {
        assert!(cores.core(other(end)).bytes == bytes);
    }
}

#[test]
fn a_session_recovers_its_channel_as_often_as_it_is_lost() {
    let mut cores = TwoCores::open(Settings::default());
    let mut written = [Vec::new(), Vec::new()];
    for cut in 0..2_000u32 {
        for (end, written) in ENDS.into_iter().zip(&mut written) {
            let bytes = cut.to_be_bytes();
            assert_eq!(cores.write(end, &bytes), 4);
            written.extend_from_slice(&bytes);
            lose(&mut cores, end);
        }
        cores.wait(1_000);
        for end in ENDS {
            lose(&mut cores, end);
        }
        cores.connect();
        cores.wait(1_000);
        cores.run();
    }

    for (end, written) in ENDS.into_iter().zip(written) {
        assert_eq!(cores.core(end).texts.len(), 2_001);
        assert!(cores.core(other(end)).bytes == written);
        assert_eq!(cores.core(end).events, []);
    }
}

#[test]
fn a_handshake_survives_a_connection_that_is_lost_and_each_message_that_is() {
    // The state, the three messages and their acknowledgements.
    for lost in 0..7 {
        let mut cores = TwoCores::new(Settings::default());
        cores.connect();
        let mut count = 0;
        cores.run_over(|_, messages| {
            let arrives = |_: &Bytes| {
                count += 1;
                count != lost + 1
            };
            messages.into_iter().filter(arrives).collect()
        });

        cores.wait(100);
        cores.connect();
        for _ in 0..3 {
            cores.wait(500);
            cores.run();
        }

        for end in ENDS {
            let events = &cores.core(end).events;
            assert!(
                matches!(events[..], [Event::Open { .. }]),
                "{lost}: {events:?}"
            );
        }
    }
}

#[test]
fn a_failed_send_drops_no_data() {
    for end in ENDS {
        let mut cores = TwoCores::open(Settings::default());
        let bytes = payload(8 << 20);
        let mut left = &bytes[..];
        let mut sends = 0;
        // Two sends out of three fail.
        for _ in 0..400 {
            write_on(&mut cores, end, &mut left);
            cores.run_over(|_, messages| {
                let succeeds = |_: &Bytes| {
                    sends += 1;
                    sends % 3 == 0
                };
                messages.into_iter().filter(succeeds).collect()
            });
            cores.wait(100);
        }
        assert_eq!(left, b"");
        assert!(cores.core(other(end)).bytes == bytes);
    }
}

#[test]
fn no_more_than_256_messages_are_sent_again_in_100_ms() {
    for end in ENDS {
        let mut cores = TwoCores::open(Settings::default());
        cores.write(end, &payload(1 << 20));
        let lost = lose(&mut cores, end);

        cores.wait(500);
        for piece in lost.chunks(256) {
            assert_eq!(lose(&mut cores, end), piece);
            cores.wait(99);
            assert!(sent(&mut cores, end).is_empty());
            cores.wait(1);
        }
        // The first was sent again 400 ms ago.
        assert_eq!(next_call(&mut cores, end), Some(100));
    }
}

#[test]
fn an_end_that_hears_nothing_sends_one_message_again_until_it_does() {
    for end in ENDS {
        let mut cores = TwoCores::open(Settings::default());
        cores.write(end, &payload(100 * 1024));
        let lost = lose(&mut cores, end);
        cores.wait(500);
        assert_eq!(lose(&mut cores, end), lost);

        for _ in 0..5 {
            assert_eq!(next_call(&mut cores, end), Some(500));
            cores.wait(500);
            assert_eq!(lose(&mut cores, end), lost[..1]);
        }
        // A message that was not sent again yet is, when it is its time.
        cores.wait(100);
        cores.write(end, b"another");
        let another = lose(&mut cores, end);
        cores.wait(400);
        assert_eq!(lose(&mut cores, end), lost[..1]);
        cores.wait(100);
        assert_eq!(lose(&mut cores, end), another);

        // An acknowledgement, and all the others go again.
        cores.wait(400);
        assert_eq!(sent(&mut cores, end), lost[..1]);
        cores.run();
        assert_eq!(cores.core(other(end)).bytes.len(), 100 * 1024);
        cores.wait(500);
        cores.run();
        assert_eq!(cores.core(other(end)).bytes.len(), 100 * 1024 + 7);
        assert_eq!(next_call(&mut cores, end), None);
    }
}

#[test]
fn an_end_that_is_connected_again_sends_again_all_that_waited() {
    for end in ENDS {
        let mut cores = TwoCores::open(Settings::default());
        cores.write(end, &payload(100 * 1024));
        let lost = lose(&mut cores, end);
        for _ in 0..10 {
            cores.wait(500);
            lose(&mut cores, end);
        }

        cores.wait(1000);
        lose(&mut cores, end);
        let now = cores.now;
        let token = "token";
        cores.core(end).handle(now, Input::Connected { token });

        // But for the one that was sent this moment.
        assert_eq!(sent(&mut cores, end), lost[1..]);
    }
}

/// An acknowledgement that an end gets, of a message of a stream.
fn acknowledgement(like: &Bytes, kind: &str, sequence: impl Display) -> Bytes {
    let payload = format!(
        r#"{{"AcknowledgedMessageType":"{kind}","AcknowledgedMessageId":"","AcknowledgedMessageSequenceNumber":{sequence},"IsSequentialMessage":true}}"#
    );
    let mut message = service(like, "acknowledge").to_vec();
    message.truncate(116);
    message.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    message.extend_from_slice(payload.as_bytes());
    message.into()
}

/// The kind of message that is the stream an end sends.
fn kind(end: End) -> &'static str {
    match end {
        End::Client => "input_stream_data",
        End::Agent => "output_stream_data",
    }
}

/// Writes to an end for so many rounds, with every other message acknowledged and
/// the others never. Says how much was taken.
fn write_half_acknowledged(cores: &mut TwoCores, end: End, rounds: usize) -> usize {
    let bytes = payload(1 << 20);
    let mut taken = 0;
    for _ in 0..rounds {
        taken += cores.write(end, &bytes);
        let now = cores.now;
        for message in std::mem::take(&mut cores.core(end).outgoing) {
            let sequence = sequence(&message);
            if sequence % 2 == 0 {
                let acknowledged = acknowledgement(&message, kind(end), sequence);
                cores.core(end).handle(now, Input::Message(acknowledged));
            }
        }
    }
    taken
}

/// AWS's client does not acknowledge some of what it got, and does not when it is
/// sent again either. It keeps 10,000 messages before their turn, so one was taken
/// when more than that after it were acknowledged.
#[test]
fn an_agent_goes_on_though_its_client_never_acknowledges_some_messages() {
    let mut cores = TwoCores::open(Settings::default());
    let taken = write_half_acknowledged(&mut cores, End::Agent, 50);
    // But for the last one, the window is never full.
    assert!(taken >= 49 << 20, "{taken} bytes");
}

#[test]
fn no_more_than_16_mib_wait_to_be_acknowledged() {
    let mut cores = TwoCores::open(Settings::default());
    let taken = write_half_acknowledged(&mut cores, End::Client, 50);
    let messages = taken / 1024;
    let kept = messages / 2 * (1024 + 120);
    assert!((15 << 20..=17 << 20).contains(&kept), "{kept} bytes");
    cores.client.events.clear();

    // All that waits is sent again, and then there is room.
    cores.wait(500);
    for _ in 0..messages {
        let now = cores.now;
        let Some(message) = cores.client.outgoing.pop() else {
            break;
        };
        let acknowledged = acknowledgement(&message, kind(End::Client), sequence(&message));
        cores.client.handle(now, Input::Message(acknowledged));
    }
    assert_eq!(cores.client.events, [Event::Writable]);
    assert!(cores.write(End::Client, &payload(1024)) == 1024);
}

#[test]
fn an_acknowledgement_of_what_was_not_sent_changes_nothing() {
    for end in ENDS {
        for paused_first in [false, true] {
            let (mut cores, lost) = paused(end);
            let next = sequence(&lost) + 1;
            let now = cores.now;
            if !paused_first {
                let start = service(&lost, "start_publication");
                cores.core(end).handle(now, Input::Message(start));
            }
            let bytes = payload(1 << 20);
            // While it is paused, this is not sent.
            let taken = match paused_first {
                false => 0,
                true => cores.write(end, b"not sent"),
            };

            let numbers = [next, next + 1, 1 << 40, i64::MAX, -1, i64::MIN].map(i128::from);
            let beyond = [i128::from(i64::MAX) + 1, i128::MAX, i128::MIN];
            let bad = numbers.into_iter().chain(beyond);
            let bad = bad.map(|number| acknowledgement(&lost, kind(end), number));
            let mut bad: Vec<Bytes> = bad.collect();
            bad.push(acknowledgement(&lost, kind(other(end)), next - 1));
            bad.push(acknowledgement(&lost, kind(end), "1.5"));
            bad.push(acknowledgement(&lost, kind(end), "[".repeat(60_000)));
            bad.push(service(&lost, "acknowledge"));
            for message in bad {
                cores.core(end).handle(now, Input::Message(message));
            }

            // The window is where it was, and nothing that was to be sent is gone.
            let window = cores.write(end, &bytes);
            assert_eq!(window, (1023 - taken.min(1)) * 1024);
            cores.run();
            cores.wait(500);
            cores.run();
            assert_eq!(cores.core(other(end)).bytes.len(), 8 + taken + window);
        }
    }
}

#[test]
fn a_message_that_is_lost_again_and_again_is_not_given_up() {
    for end in ENDS {
        let mut cores = TwoCores::open(Settings::default());
        cores.write(end, b"the first");
        let first = lose(&mut cores, end)[0];
        let mut written = 9;

        for _ in 0..25 {
            for _ in 0..600 {
                written += cores.write(end, b".");
            }
            cores.run_over(|_, messages| {
                let arrives = |message: &Bytes| {
                    sequence(message) != first || stream(std::slice::from_ref(message)).is_empty()
                };
                messages.into_iter().filter(arrives).collect()
            });
            cores.wait(500);
        }
        // It went on until the other end could keep no more.
        assert!(written > 10_000);
        assert_eq!(cores.core(other(end)).bytes, b"");

        for _ in 0..5 {
            cores.run();
            cores.wait(500);
        }
        assert_eq!(cores.core(other(end)).bytes.len(), written);
    }
}

#[test]
fn a_driver_that_takes_nothing_out_does_not_make_a_core_grow() {
    for end in ENDS {
        let mut cores = TwoCores::open(Settings::default());
        cores.write(other(end), &payload(1024));
        let message = take_message(&mut cores, other(end));
        let next = sequence(&message);
        let now = time(cores.now);
        let session = &mut cores.core(end).session;

        for (sequence, length) in [(next - 1, 0), (next, 1024), (next, 0), (i64::MIN, 0)] {
            for at in 0..20_000 {
                let sequence = match length {
                    0 => sequence,
                    _ => sequence + at,
                };
                let message = forge(&message, sequence, &payload(length));
                session.handle(now, Input::Message(message));
            }
        }

        let (mut bytes, mut frames) = (0, 0);
        for _ in 0..100_000 {
            match session.poll(now) {
                Output::Event(Event::Bytes(piece)) => bytes += piece.len(),
                Output::Event(event) => panic!("{event:?}"),
                Output::Send(_) => frames += 1,
                Output::Wait(_) => break,
            }
        }
        assert!(bytes <= 1 << 20, "{bytes} bytes");
        assert!(frames <= 4096, "{frames} frames");
    }
}

#[test]
fn a_message_that_is_longer_than_any_is_passed_over() {
    for end in ENDS {
        let mut cores = TwoCores::open(Settings::default());
        cores.write(other(end), b"a message");
        let message = take_message(&mut cores, other(end));
        let now = cores.now;
        let core = cores.core(end);

        let long = forge(&message, sequence(&message), &payload(128 << 10));
        core.handle(now, Input::Message(long));
        assert_eq!((core.outgoing.len(), core.bytes.len()), (0, 0));

        let longest = forge(&message, sequence(&message), &payload(65_535));
        core.handle(now, Input::Message(longest));
        assert_eq!((core.outgoing.len(), core.bytes.len()), (1, 65_535));
    }
}

#[test]
fn what_came_in_is_put_out_before_the_end_though_it_is_not_read() {
    for end in ENDS {
        let mut cores = TwoCores::open(Settings::default());
        cores.write(other(end), b"the last bytes");
        let message = take_message(&mut cores, other(end));
        let now = time(cores.now);
        let session = &mut cores.core(end).session;
        session.handle(now, Input::Reading(false));
        session.handle(now, Input::Message(message.clone()));
        session.handle(now, Input::Message(service(&message, "channel_closed")));

        let mut events = Vec::new();
        for _ in 0..10 {
            if let Output::Event(event) = session.poll(now) {
                events.push(event);
            }
        }
        let last = Event::Bytes("the last bytes".into());
        let ended = Event::Ended(Error::ChannelClosed(String::new()));
        assert_eq!(events, [last, ended]);
    }
}

/// How much a core puts out in one go.
fn drain(session: &mut Session<Random>, now: UnixMillis) -> usize {
    for count in 0..100_000 {
        match session.poll(now) {
            Output::Wait(Some(next)) => {
                assert!(next > now);
                return count;
            }
            Output::Wait(None) => return count,
            Output::Event(Event::Ended(error)) => panic!("{error}"),
            _ => {}
        }
    }
    panic!("more and more comes out");
}

#[test]
fn a_hostile_peer_neither_breaks_a_core_nor_makes_it_grow() {
    for end in ENDS {
        for seed in 1..=4 {
            let mut cores = TwoCores::open(Settings::default());
            cores.write(other(end), b"like any");
            let like = take_message(&mut cores, other(end));
            let mut now = cores.now;
            let session = &mut cores.core(end).session;
            let mut random = random(seed);
            let mut below = |limit: u64| {
                let mut bytes = [0; 8];
                random(&mut bytes);
                u64::from_be_bytes(bytes) % limit
            };
            let bytes = payload(64 * 1024);
            let (mut taken, mut most) = (0, 0);
            for _ in 0..5_000 {
                let sequence = match below(8) {
                    0 => i64::MAX,
                    1 => i64::MIN,
                    2 => i64::MAX - below(100) as i64,
                    3 => -(below(100) as i64),
                    _ => below(2_000) as i64,
                };
                let message = match below(6) {
                    0 | 1 => forge(&like, sequence, &bytes[..below(2_000) as usize]),
                    2 | 3 => acknowledgement(&like, kind(end), sequence),
                    4 => service(&like, "pause_publication"),
                    _ => service(&like, "start_publication"),
                };
                session.handle(time(now), Input::Message(message));
                match below(10) {
                    0 => taken += session.handle(time(now), Input::Write(&bytes)),
                    1 => drop(session.handle(time(now), Input::Reading(below(2) == 0))),
                    2 => drop(session.handle(time(now), Input::Connected { token: "token" })),
                    3 => now = now.saturating_add(below(1_000)),
                    4 => now -= below(10),
                    5 => most = most.max(drain(session, time(now))),
                    _ => {}
                }
            }
            assert!(taken <= 64 << 20, "{taken} bytes");
            assert!(most < 10_000, "{most} in one go");
        }
    }
}
