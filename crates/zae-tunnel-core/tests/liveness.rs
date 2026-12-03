//! What a core does about a connection that is dead, and about a session that is
//! gone.

mod two_cores;

use std::time::Duration;

use bytes::Bytes;
use two_cores::{End, Random, TwoCores, agent_role, client_role, forge, random, time};
use zae_tunnel_core::session::{
    Error, Event, Input, Settings,
    plain::{self, PlainSession},
};

const ENDS: [End; 2] = [End::Client, End::Agent];

/// How long it is until a session wants to be called.
fn next_call(cores: &mut TwoCores, end: End) -> Option<u64> {
    let now = cores.now;
    cores.core(end).next_call.map(|time| time - now)
}

#[test]
fn a_driver_is_asked_to_reconnect_at_once_and_then_after_waits_that_double_to_a_minute() {
    for end in ENDS {
        let mut cores = TwoCores::open(Settings::default());
        let now = cores.now;
        cores.core(end).handle(now, Input::Disconnected);
        assert_eq!(cores.core(end).events, [Event::Reconnect]);
        assert_eq!(next_call(&mut cores, end), None);

        for seconds in [1, 2, 4, 8, 16, 32, 60, 60] {
            cores.core(end).events.clear();
            let now = cores.now;
            cores.core(end).handle(now, Input::Disconnected);
            assert_eq!(next_call(&mut cores, end), Some(seconds * 1000));
            cores.wait(seconds * 1000 - 1);
            assert_eq!(cores.core(end).events, []);
            cores.wait(1);
            assert_eq!(cores.core(end).events, [Event::Reconnect]);
        }
    }
}

/// A connection on which the other end is heard begins the waits again.
#[test]
fn a_driver_is_asked_at_once_after_a_connection_that_worked_and_once_a_second_at_most() {
    for end in ENDS {
        let mut cores = TwoCores::open(Settings::default());
        for _ in 0..5 {
            let now = cores.now;
            cores.core(end).handle(now, Input::Disconnected);
            cores.core(end).handle(now, Input::Disconnected);
        }
        cores.wait(3_600_000);
        cores.core(end).events.clear();
        cores.connect();
        cores.write(end, b"heard");
        cores.run();

        let now = cores.now;
        cores.core(end).handle(now, Input::Disconnected);
        assert_eq!(next_call(&mut cores, end), Some(1000));
        cores.wait(1000);
        assert_eq!(cores.core(end).events, [Event::Reconnect]);

        cores.connect();
        cores.write(end, b"heard");
        cores.run();
        cores.wait(1000);
        cores.core(end).events.clear();
        let now = cores.now;
        cores.core(end).handle(now, Input::Disconnected);
        assert_eq!(cores.core(end).events, [Event::Reconnect]);
    }
}

#[test]
fn nothing_is_sent_while_there_is_no_connection_and_all_of_it_is_on_the_next() {
    for end in ENDS {
        let mut cores = TwoCores::open(Settings::default());
        assert_eq!(cores.write(other(end), b"late"), 4);
        let late = cores.core(other(end)).outgoing.remove(0);
        cores.write(end, b"lost, ");
        cores.core(end).outgoing.clear();

        let now = cores.now;
        cores.core(end).handle(now, Input::Disconnected);
        assert_eq!(cores.write(end, b"and kept"), 8);
        cores.core(end).handle(now, Input::Message(late));
        cores.wait(3_600_000);
        let core = cores.core(end);
        assert_eq!((core.outgoing.len(), core.next_call), (0, None));
        // What comes in all the same is not lost.
        assert_eq!(core.bytes, b"late");

        cores.connect();
        cores.run();
        assert_eq!(cores.core(other(end)).bytes, b"lost, and kept");
        assert_eq!(cores.core(end).bytes, b"late");
    }
}

/// Settings with the time after which a connection is dead.
fn answer_timeout(seconds: u64) -> Settings {
    Settings {
        answer_timeout: Some(Duration::from_secs(seconds)),
        ..Settings::default()
    }
}

/// Lets time pass, with each core called whenever it wants to be, over a link that
/// carries nothing.
fn wait_cut_off(cores: &mut TwoCores, millis: u64) {
    let until = cores.now + millis;
    for _ in 0..100_000 {
        for end in ENDS {
            cores.core(end).outgoing.clear();
        }
        let calls = ENDS.map(|end| cores.core(end).next_call);
        let next = calls.into_iter().flatten().min().unwrap_or(until);
        let next = next.min(until);
        cores.wait(next - cores.now);
        if next == until {
            return;
        }
    }
    panic!("it wants to be called again and again");
}

#[test]
fn a_connection_is_dead_when_what_was_sent_is_not_answered_in_time() {
    for end in ENDS {
        for seconds in [5, 2] {
            let mut cores = TwoCores::open(answer_timeout(seconds));
            cores.write(end, b"lost");
            wait_cut_off(&mut cores, seconds * 1000 - 1);
            assert_eq!(cores.core(end).events, []);
            assert_eq!(next_call(&mut cores, end), Some(1));
            wait_cut_off(&mut cores, 1);
            assert_eq!(cores.core(end).events, [Event::Reconnect]);
            // It is asked once, and nothing goes out on a connection that is dead.
            assert_eq!(cores.core(end).outgoing.len(), 0);
            assert_eq!(next_call(&mut cores, end), None);
            wait_cut_off(&mut cores, 3_600_000);
            assert_eq!(cores.core(end).events, [Event::Reconnect]);
        }
    }
}

/// It is the silence that is counted: a transfer takes longer on a slow link than
/// the time there is for an answer, and an answer to a part of it is one.
#[test]
fn a_connection_on_which_the_other_end_is_heard_is_not_dead() {
    for end in ENDS {
        let mut cores = TwoCores::open(answer_timeout(5));
        cores.write(end, &vec![7; 100 * 1024]);
        let mut sent = std::mem::take(&mut cores.core(end).outgoing);
        for message in sent.drain(..10) {
            cores.wait(4_999);
            cores.core(end).outgoing.clear();
            let now = cores.now;
            cores.core(other(end)).handle(now, Input::Message(message));
            for answer in std::mem::take(&mut cores.core(other(end)).outgoing) {
                cores.core(end).handle(now, Input::Message(answer));
            }
            assert_eq!(cores.core(end).events, []);
        }
        wait_cut_off(&mut cores, 4_999);
        assert_eq!(cores.core(end).events, []);
        wait_cut_off(&mut cores, 1);
        assert_eq!(cores.core(end).events, [Event::Reconnect]);
    }
}

/// A driver that was held up hands over what came in meanwhile, which is heard
/// before anything is made of the time.
#[test]
fn an_answer_that_is_handed_over_late_is_an_answer() {
    for end in ENDS {
        let mut cores = TwoCores::open(answer_timeout(5));
        cores.write(end, b"asked");
        let asked = cores.core(end).outgoing.remove(0);
        let now = cores.now;
        cores.core(other(end)).handle(now, Input::Message(asked));
        let answer = cores.core(other(end)).outgoing.remove(0);

        cores.now += 60_000;
        let now = cores.now;
        cores.core(end).handle(now, Input::Message(answer));
        assert_eq!(cores.core(end).events, []);
        assert_eq!(next_call(&mut cores, end), None);
    }
}

#[test]
fn an_end_that_does_not_read_is_not_dead() {
    for end in ENDS {
        let mut cores = TwoCores::open(answer_timeout(5));
        let bytes = vec![7; 4 << 20];
        let now = cores.now;
        cores.core(other(end)).handle(now, Input::Reading(false));

        let mut written = 0;
        for _ in 0..1_000 {
            written += cores.write(end, &bytes[written..]);
            cores.run();
            cores.wait(100);
        }
        assert!((1 << 20..=2 << 20).contains(&written), "{written} bytes");
        assert!(!cores.core(end).events.contains(&Event::Reconnect));

        let now = cores.now;
        cores.core(other(end)).handle(now, Input::Reading(true));
        for _ in 0..1_000 {
            written += cores.write(end, &bytes[written..]);
            cores.run();
            cores.wait(100);
        }
        assert!(cores.core(other(end)).bytes == bytes);
    }
}

#[test]
fn an_end_that_is_paused_waits_for_no_answer() {
    for end in ENDS {
        let mut cores = TwoCores::open(answer_timeout(5));
        cores.write(end, b"before");
        let like = cores.core(end).outgoing.remove(0);
        pause(&mut cores, end, &like, "pause_publication");
        cores.wait(3_600_000);
        let core = cores.core(end);
        assert_eq!((core.next_call, &core.events[..]), (None, &[][..]));

        // It waits from when it may be answered again.
        pause(&mut cores, end, &like, "start_publication");
        wait_cut_off(&mut cores, 4_999);
        assert_eq!(cores.core(end).events, []);
        wait_cut_off(&mut cores, 1);
        assert_eq!(cores.core(end).events, [Event::Reconnect]);
    }
}

/// AWS's service pauses an end, or starts it.
fn pause(cores: &mut TwoCores, end: End, like: &Bytes, kind: &str) {
    let mut message = forge(like, 0, b"").to_vec();
    message[4..36].copy_from_slice(format!("{kind:32}").as_bytes());
    message[112..116].fill(0);
    let now = cores.now;
    cores.core(end).handle(now, Input::Message(message.into()));
}

fn other(end: End) -> End {
    match end {
        End::Client => End::Agent,
        End::Agent => End::Client,
    }
}

/// What a plain session says has happened.
fn plain_events(session: &mut PlainSession<Random>, now: u64) -> Vec<plain::Event> {
    let mut events = Vec::new();
    for _ in 0..100 {
        match session.poll(time(now)) {
            plain::Output::Event(event) => events.push(event),
            plain::Output::Send(_) => {}
            plain::Output::Wait(_) => return events,
        }
    }
    panic!("it goes on and on");
}

/// A plain session that carries streams says it too.
#[test]
fn a_plain_session_is_connected_again_and_ends_when_it_is_gone() {
    for role in [client_role(), agent_role()] {
        let mut session = PlainSession::new(role, Settings::default(), random(1));
        let now = 1_764_633_600_000;
        let token = "token";
        session.handle(time(now), plain::Input::Connected { token });
        session.handle(time(now), plain::Input::Disconnected);
        let reconnect = [plain::Event::Reconnect];
        assert_eq!(plain_events(&mut session, now), reconnect);
        session.handle(time(now), plain::Input::Disconnected);
        assert_eq!(plain_events(&mut session, now), []);
        assert_eq!(plain_events(&mut session, now + 1000), reconnect);

        session.handle(time(now + 1000), plain::Input::Lost);
        let lost = plain::Event::Ended(plain::Error::Session(Error::Lost));
        assert_eq!(plain_events(&mut session, now + 1000), [lost]);
    }
}
