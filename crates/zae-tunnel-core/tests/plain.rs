//! A plain session between two cores joined in memory: with smux version 1, and
//! without, as AWS's client and agent have it.

mod two_cores;

use std::collections::BTreeMap;

use two_cores::{
    End, payload,
    plain::{TwoPlain, agent_role},
    stream, time,
};
use zae_tunnel_core::session::{
    self, Role,
    plain::{Error, Event, Input, Output, StreamId},
};

#[test]
fn two_cores_open_use_and_close_several_streams_over_one_session() {
    let mut cores = TwoPlain::open();
    let streams = [(); 3].map(|()| cores.open_stream());
    assert_eq!(cores.agent.events(), streams.map(Event::Opened));

    for (at, &stream) in streams.iter().enumerate() {
        let (there, back) = (payload(5000 + at), payload(70_000 + at));
        assert_eq!(cores.write(End::Client, stream, &there), there.len());
        // It takes what fits.
        let count = cores.write(End::Agent, stream, &back);
        assert_eq!(count, 64 * 1024);
        cores.run();
        assert_eq!(cores.agent.events(), [Event::Writable(stream)]);
        cores.write(End::Agent, stream, &back[count..]);
        cores.run();
        assert_eq!(cores.agent.bytes[&stream], there);
        assert_eq!(cores.client.bytes[&stream], back);
    }

    let [first, second, third] = streams;
    cores.write(End::Client, first, b"the last");
    cores.close(End::Client, first);
    cores.write(End::Agent, second, b"the last, too");
    cores.close(End::Agent, second);
    cores.run();
    assert_eq!(cores.agent.events(), [Event::Closed(first)]);
    assert_eq!(cores.client.events(), [Event::Closed(second)]);
    assert!(cores.agent.bytes[&first].ends_with(b"the last"));
    assert!(cores.client.bytes[&second].ends_with(b"the last, too"));

    // The other goes on, and one more opens.
    let fourth = cores.open_stream();
    for stream in [third, fourth] {
        cores.write(End::Client, stream, b"more");
        cores.run();
        assert!(cores.agent.bytes[&stream].ends_with(b"more"));
    }
    for stream in [first, second] {
        assert_eq!(cores.write(End::Client, stream, b"closed"), 0);
        assert_eq!(cores.write(End::Agent, stream, b"closed"), 0);
    }
}

/// The frame with which smux keeps a connection alive, in its published format.
const NOP: [u8; 8] = [1, 3, 0, 0, 0, 0, 0, 0];

/// How long it is until a core wants to be called.
fn next_call(cores: &mut TwoPlain, end: End) -> Option<u64> {
    let now = cores.now;
    cores.core(end).next_call.map(|time| time - now)
}

#[test]
fn an_end_keeps_smux_alive_only_for_a_version_that_awss_end_does_so_for() {
    let frames = |messages: &[bytes::Bytes]| -> Vec<bytes::Bytes> {
        let messages = stream(messages).into_iter();
        messages.map(|message| message.payload).collect()
    };
    // The agent after 1.2.331.0, and the client after 3.1.1511.0, as with AWS's.
    for (client, agent, alive) in [
        ("1.2.331.0", "3.1.1511.0", [true, true]),
        // One that is too short does not multiplex, for AWS's client.
        ("1.2.331", "3.1.1512", [true, false]),
        ("1.1.70.0", "3.0.197.0", [true, true]),
        ("1.2.331.1", "3.1.1511.0", [false, true]),
        ("1.2.331.0", "3.1.1511.1", [true, false]),
        ("1.2.896.0", "3.3.5828.0", [false, false]),
        // These do not multiplex.
        ("1.1.69.0", "3.0.196.0", [false, false]),
    ] {
        let [by_agent, by_client] = alive;
        let mut cores = TwoPlain::versions(client, agent);
        cores.connect();
        for (end, alive) in [(End::Agent, by_agent), (End::Client, by_client)] {
            let call = alive.then_some(10_000);
            assert_eq!(next_call(&mut cores, end), call, "{client} {agent}");
        }
        // Not longer: an end that keeps alive ends when the other does not.
        for _ in 0..2 {
            cores.wait(9_999);
            assert_eq!(cores.agent.outgoing.len(), 0);
            assert_eq!(cores.client.outgoing.len(), 0);
            cores.wait(1);
            let (from_agent, from_client) = (&cores.agent.outgoing, &cores.client.outgoing);
            assert_eq!(frames(from_agent), vec![&NOP[..]; by_agent.into()]);
            assert_eq!(frames(from_client), vec![&NOP[..]; by_client.into()]);
            cores.run();
        }
    }
}

#[test]
fn a_smux_that_is_kept_alive_ends_when_nothing_comes_for_30_seconds() {
    let mut cores = TwoPlain::versions("1.2.331.0", "3.1.1511.0");
    cores.connect();
    cores.wait(20_000);
    cores.run();

    // What came before the first 30 seconds were over counts for them.
    for end in [End::Client, End::Agent] {
        cores.core(end).outgoing.clear();
    }
    let mut waited = 0;
    while cores.agent.events.is_empty() && waited < 100 {
        cores.wait(1000);
        waited += 1;
        for end in [End::Client, End::Agent] {
            cores.core(end).outgoing.clear();
        }
    }

    assert_eq!(waited, 10 + 30);
    for end in [End::Client, End::Agent] {
        let core = cores.core(end);
        assert_eq!(core.events(), [Event::Ended(Error::TimedOut)]);
        assert_eq!(core.next_call, None);
    }
}

#[test]
fn a_smux_that_has_no_room_for_more_does_not_end_for_want_of_it() {
    let mut cores = TwoPlain::versions("1.2.331.0", "3.1.1511.0");
    cores.connect();
    let stream = cores.open_stream();
    cores.agent.events();
    cores.reading(End::Agent, stream, false);
    for _ in 0..200 {
        cores.write(End::Client, stream, &payload(64 * 1024));
        cores.run();
    }

    for _ in 0..100 {
        cores.wait(1000);
        cores.run();
    }

    assert_eq!(cores.agent.events(), []);
}

/// Whether each end says that a session is multiplexed, the client first.
fn multiplexed(mut cores: TwoPlain) -> [bool; 2] {
    cores.connect().map(|events| match events[0] {
        Event::Open { multiplexed, .. } => multiplexed,
        _ => panic!("{events:?}"),
    })
}

#[test]
fn an_agent_multiplexes_from_the_first_version_of_a_client_that_awss_agent_does_with() {
    // agent/session/plugins/port/port.go: not before 1.1.70.
    for (client, multiplexes) in [
        ("1.1.70", true),
        ("1.1.70.0", true),
        ("1.1.71", true),
        ("1.2.0.0", true),
        ("2", true),
        ("1.1.69", false),
        ("1.1.69.9999", false),
        ("1.1", false),
        ("0.9.0.0", false),
        ("", false),
        ("1.1.99999999999999999999", true),
        ("1.1.x", true),
        ("-1.1.70", false),
    ] {
        let [_, agent] = multiplexed(TwoPlain::versions(client, "3.0.197.0"));
        assert_eq!(agent, multiplexes, "{client}");
    }
}

#[test]
fn a_client_multiplexes_after_the_last_version_of_an_agent_that_awss_client_does_not_with() {
    // src/version/versionvalidator.go and src/config/config.go: after 3.0.196.0,
    // and with a version that is as long.
    for (agent, multiplexes) in [
        ("3.0.197.0", true),
        ("3.0.196.1", true),
        ("4.0.0.0", true),
        ("3.0.196.0", false),
        ("2.9.999.9", false),
        ("3.0.197", false),
        ("4.0.0.0.0", false),
        ("3.0.x.0", false),
        ("4.x.x.x", true),
        ("3.0.99999999999999999999.0", false),
        ("", false),
    ] {
        let [client, _] = multiplexed(TwoPlain::versions("1.2.896.0", agent));
        assert_eq!(client, multiplexes, "{agent}");
    }
}

fn port_role(port_type: Option<&str>) -> Role {
    let Role::Agent {
        version,
        instance_id,
        session_id,
        ..
    } = agent_role("3.3.5828.0")
    else {
        unreachable!()
    };
    let properties = port_type.map(|it| ("type".into(), it.into()));
    Role::Agent {
        version,
        instance_id,
        session_id,
        properties: BTreeMap::from_iter(properties),
    }
}

fn client_role() -> Role {
    let version = "1.2.896.0".into();
    Role::Client { version }
}

#[test]
fn a_session_is_multiplexed_only_where_its_document_says_it_forwards_a_port() {
    let cores = |port_type| TwoPlain::roles(client_role(), port_role(port_type));

    assert_eq!(multiplexed(cores(Some("LocalPortForwarding"))), [true; 2]);
    for port_type in [None, Some(""), Some("SomethingElse")] {
        assert_eq!(multiplexed(cores(port_type)), [false; 2]);
    }
}

#[test]
fn a_session_for_another_use_of_a_port_carries_one_stream() {
    let mut cores = TwoPlain::roles(client_role(), port_role(None));
    cores.connect();
    let stream = cores.open_stream();
    cores.write(End::Client, stream, b"one");
    cores.run();
    let opened = *cores.agent.bytes.keys().next().unwrap();

    cores.close(End::Client, stream);
    cores.close(End::Agent, opened);
    cores.run();

    assert_eq!(cores.client.session.open(time(cores.now)), None);
    assert_eq!(cores.client.outgoing, [] as [bytes::Bytes; 0]);
}

/// Two cores that do not multiplex, with the stream the agent opened.
fn single() -> (TwoPlain, StreamId) {
    let mut cores = TwoPlain::versions("1.1.69.0", "3.0.196.0");
    let [_, agent] = cores.connect();
    let [Event::Open { .. }, Event::Opened(stream)] = agent[..] else {
        panic!("{agent:?}");
    };
    (cores, stream)
}

#[test]
fn two_cores_that_do_not_multiplex_carry_one_stream_after_another() {
    let (mut cores, first_app) = single();
    let first = cores.open_stream();
    assert_eq!(cores.client.session.open(time(cores.now)), None);
    assert_eq!(cores.agent.session.open(time(cores.now)), None);
    cores.write(End::Client, first, &payload(5000));
    cores.write(End::Agent, first_app, &payload(6000));
    cores.run();
    assert_eq!(cores.agent.bytes[&first_app], payload(5000));
    assert_eq!(cores.client.bytes[&first], payload(6000));

    cores.close(End::Client, first);
    cores.run();
    assert_eq!(cores.agent.events(), [Event::Closed(first_app)]);
    assert_eq!(cores.write(End::Agent, first_app, b"late"), 0);

    let second = cores.open_stream();
    assert_eq!(cores.agent.events(), []);
    cores.write(End::Client, second, b"two");
    cores.run();
    let [Event::Opened(second_app)] = cores.agent.events()[..] else {
        panic!("not opened");
    };
    assert_ne!(first_app, second_app);
    assert_eq!(cores.agent.bytes[&second_app], b"two");

    // The app closes its end, and the client's next bytes are for another.
    cores.close(End::Agent, second_app);
    cores.run();
    assert_eq!(cores.client.events(), []);
    cores.write(End::Client, second, b"three");
    cores.run();
    let [Event::Opened(third_app)] = cores.agent.events()[..] else {
        panic!("not opened");
    };
    assert_eq!(cores.agent.bytes[&third_app], b"three");
}

#[test]
fn what_an_app_says_first_waits_for_the_clients_first_stream() {
    let (mut cores, app) = single();
    cores.write(End::Agent, app, b"hello");
    cores.run();
    assert_eq!(cores.client.bytes.len(), 0);

    let stream = cores.open_stream();

    assert_eq!(cores.client.bytes[&stream], b"hello");
}

#[test]
fn what_is_late_from_one_stream_is_not_read_on_the_next() {
    let (mut cores, app) = single();
    let first = cores.open_stream();
    cores.write(End::Client, first, b"one");
    cores.run();

    cores.close(End::Client, first);
    let late = std::mem::take(&mut cores.client.outgoing);
    cores.write(End::Agent, app, b"late");
    cores.run();
    let second = cores.open_stream();
    cores.write(End::Agent, app, b"and later");
    cores.run();
    assert_eq!(cores.client.bytes.len(), 0);

    cores.client.outgoing = late;
    cores.write(End::Client, second, b"two");
    cores.run();
    let Some(Event::Opened(app)) = cores.agent.events().pop() else {
        panic!("not opened");
    };
    cores.write(End::Agent, app, b"its own");
    cores.run();
    assert_eq!(cores.client.bytes[&second], b"its own");
}

#[test]
fn a_stream_that_is_not_read_holds_back_a_session_that_does_not_multiplex() {
    let (mut cores, app) = single();
    let stream = cores.open_stream();
    cores.reading(End::Agent, app, false);

    let bytes = payload(4 << 20);
    let mut written = 0;
    for _ in 0..100 {
        written += cores.write(End::Client, stream, &bytes[written..]);
        cores.run();
        cores.wait(1000);
        cores.run();
    }
    // What the agent holds, and what the client keeps to send again.
    assert!((1 << 20..3 << 20).contains(&written), "{written}");
    assert_eq!(cores.agent.bytes.len(), 0);
    cores.client.events();

    cores.reading(End::Agent, app, true);
    for _ in 0..200 {
        cores.wait(1000);
        cores.run();
        written += cores.write(End::Client, stream, &bytes[written..]);
        cores.run();
    }
    assert_eq!(written, bytes.len());
    assert!(cores.client.events().contains(&Event::Writable(stream)));
    assert!(cores.agent.bytes[&app] == bytes);
}

#[test]
fn a_close_that_finds_no_room_is_said_once_when_there_is_room() {
    let (mut cores, app) = single();
    cores.write(End::Agent, app, b"hello");
    let first = cores.open_stream();
    // Nothing is acknowledged, so it takes no more than it keeps.
    let full = cores.write(End::Client, first, &payload(4 << 20));
    assert!(full < 4 << 20);
    let mut kept = std::mem::take(&mut cores.client.outgoing);
    cores.close(End::Client, first);

    for _ in 0..3 {
        let stream = cores.client.session.open(time(cores.now)).unwrap();
        // The other end is told of the stream before first.
        assert_eq!(cores.write(End::Client, stream, b"too soon"), 0);
        cores.close(End::Client, stream);
    }
    let last = cores.client.session.open(time(cores.now)).unwrap();
    assert_eq!(cores.write(End::Client, last, b"too soon"), 0);
    kept.append(&mut cores.client.outgoing);
    let flags = |messages: &[_]| {
        let messages = two_cores::stream(messages).into_iter();
        messages
            .filter(|message| message.payload_type == 10)
            .count()
    };
    assert_eq!(flags(&kept), 0);

    cores.client.outgoing = kept;
    cores.run();
    assert_eq!(cores.client.events(), [Event::Writable(last)]);
    assert_eq!(cores.agent.events(), [Event::Closed(app)]);
    assert_eq!(cores.agent.bytes[&app].len(), full);
}

#[test]
fn a_stream_that_is_not_read_holds_back_the_others_once_it_holds_4_mib_and_loses_nothing() {
    let mut cores = TwoPlain::open();
    let [stalled, other] = [(); 2].map(|()| cores.open_stream());
    cores.agent.events();
    cores.reading(End::Agent, stalled, false);
    let bytes = payload(8 << 20);
    let mut written = 0;

    while written < 3 << 20 {
        written += cores.write(End::Client, stalled, &bytes[written..]);
        cores.run();
        cores.wait(1);
    }
    cores.write(End::Client, other, b"not held back, ");
    cores.run();
    assert_eq!(cores.agent.bytes[&other], b"not held back, ");

    for _ in 0..1000 {
        written += cores.write(End::Client, stalled, &bytes[written..]);
        cores.run();
        cores.wait(500);
    }
    // What the streams hold, what the session under them does, and what the client
    // keeps to send again.
    assert!((4 << 20..7 << 20).contains(&written), "{written}");
    cores.write(End::Client, other, b"held back");
    cores.run();
    assert_eq!(cores.agent.bytes.len(), 1);
    assert_eq!(cores.agent.bytes[&other], b"not held back, ");

    cores.reading(End::Agent, stalled, true);
    for _ in 0..1000 {
        written += cores.write(End::Client, stalled, &bytes[written..]);
        cores.run();
        cores.wait(500);
        cores.run();
    }
    assert!(cores.agent.bytes[&stalled] == bytes);
    assert_eq!(cores.agent.bytes[&other], b"not held back, held back");
}

#[test]
fn a_stream_that_is_closed_unread_holds_back_nothing() {
    let mut cores = TwoPlain::open();
    let [stalled, other] = [(); 2].map(|()| cores.open_stream());
    cores.agent.events();
    cores.reading(End::Agent, stalled, false);
    for _ in 0..200 {
        cores.write(End::Client, stalled, &payload(64 * 1024));
        cores.run();
        cores.wait(500);
    }
    cores.write(End::Client, other, b"held back");
    cores.run();
    assert_eq!(cores.agent.bytes.get(&other), None);

    cores.close(End::Agent, stalled);
    for _ in 0..200 {
        cores.run();
        cores.wait(500);
    }

    assert_eq!(cores.agent.bytes[&other], b"held back");
    assert!(cores.client.events().contains(&Event::Closed(stalled)));
}

#[test]
fn a_small_write_goes_out_between_the_frames_of_a_large_one() {
    let mut cores = TwoPlain::open();
    let [large, small] = [(); 2].map(|()| cores.open_stream());
    // As much as the session takes, and then as much as the stream does.
    let mut written = 0;
    for _ in 0..100 {
        written += cores.write(End::Client, large, &payload(64 * 1024));
    }
    assert_eq!(cores.write(End::Client, large, b"no room"), 0);
    cores.write(End::Client, small, b"small");

    for _ in 0..1000 {
        for message in std::mem::take(&mut cores.client.outgoing) {
            let message = Input::Message(message);
            cores.agent.handle(cores.now, message);
            if !cores.agent.bytes.contains_key(&small) {
                continue;
            }
            // What the stream still held goes out after it.
            let before = cores.agent.bytes[&large].len();
            assert!(written - before > 16 * 1024, "{before} of {written}");
            return;
        }
        for message in std::mem::take(&mut cores.agent.outgoing) {
            let message = Input::Message(message);
            cores.client.handle(cores.now, message);
        }
    }
    panic!("it does not go out");
}

#[test]
fn what_is_written_after_the_other_end_closed_is_lost() {
    let mut cores = TwoPlain::open();
    let stream = cores.open_stream();
    cores.agent.events();
    cores.reading(End::Agent, stream, false);
    cores.write(End::Client, stream, b"the last");
    cores.close(End::Client, stream);
    cores.run();
    // It is not over for an end that has not read it all.
    assert_eq!(cores.agent.events(), []);

    let late = payload(100_000);
    assert_eq!(cores.write(End::Agent, stream, &late), late.len());
    cores.run();
    assert!(cores.client.bytes.is_empty());

    cores.reading(End::Agent, stream, true);
    assert_eq!(cores.agent.bytes[&stream], b"the last");
    assert_eq!(cores.agent.events(), [Event::Closed(stream)]);
    assert_eq!(cores.write(End::Agent, stream, &late), 0);
}

#[test]
fn a_session_that_ends_ends_its_streams_after_all_that_came_in() {
    for multiplexes in [true, false] {
        let (mut cores, app) = match multiplexes {
            true => {
                let mut cores = TwoPlain::open();
                let stream = cores.open_stream();
                cores.agent.events();
                (cores, stream)
            }
            false => single(),
        };
        let stream = match multiplexes {
            true => app,
            false => cores.open_stream(),
        };
        cores.reading(End::Agent, app, false);
        cores.write(End::Client, stream, b"not read yet");
        cores.run();
        assert_eq!(cores.agent.bytes.len(), 0);

        cores.close_channel();

        assert_eq!(cores.agent.bytes[&app], b"not read yet");
        let closed = session::Error::ChannelClosed("over".into());
        assert_eq!(cores.agent.events(), [Event::Ended(Error::Session(closed))]);
        assert_eq!(cores.write(End::Agent, app, b"late"), 0);
        assert_eq!(
            cores.client.session.open(time(cores.now)).is_some(),
            multiplexes
        );
        assert_eq!(cores.agent.session.open(time(cores.now)), None);
        cores.wait(100_000);
        assert_eq!(cores.agent.events(), []);
        assert_eq!(cores.agent.next_call, None);
    }
}

#[test]
fn streams_go_on_after_a_connection_is_lost() {
    let mut cores = TwoPlain::open();
    let stream = cores.open_stream();
    let bytes = payload(60_000);
    cores.write(End::Client, stream, &bytes);
    cores.write(End::Agent, stream, &bytes);
    cores.client.outgoing.truncate(10);
    cores.agent.outgoing.clear();
    cores.run();

    cores.connect();
    for _ in 0..10 {
        cores.wait(500);
        cores.run();
    }

    assert!(cores.agent.bytes[&stream] == bytes);
    assert!(cores.client.bytes[&stream] == bytes);
}

#[test]
fn a_driver_that_reads_once_gets_no_more_than_a_piece_of_what_waits() {
    let mut cores = TwoPlain::open();
    let stream = cores.open_stream();
    cores.reading(End::Agent, stream, false);
    let sent = payload(60_000);
    cores.write(End::Client, stream, &sent);
    cores.run();
    assert_eq!(cores.agent.bytes.get(&stream), None);

    let mut read = Vec::new();
    while read.len() < sent.len() {
        let now = time(cores.now);
        let agent = &mut cores.agent.session;
        let reading = |reading| Input::Reading { stream, reading };
        agent.handle(now, reading(true));
        let bytes = loop {
            match agent.poll(now) {
                Output::Event(Event::Bytes { bytes, .. }) => break bytes,
                Output::Wait(_) => panic!("nothing more than {}", read.len()),
                _ => {}
            }
        };
        assert!(bytes.len() <= 16 * 1024, "{}", bytes.len());
        read.extend(bytes);
        agent.handle(now, reading(false));
        let next = agent.poll(now);
        assert!(matches!(next, Output::Wait(_)), "{next:?}");
    }
    assert!(read == sent);
}
