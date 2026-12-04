//! How long a grant holds, between two cores joined in memory.

mod two_cores;

use two_cores::{
    End, payload, time,
    tunnel::{Broker, EXPIRES, RawChannel, START, TwoTunnels, broker, raw_grant},
};
use zae_tunnel_core::{
    grant::{Grant, Refusal},
    tunnel::{CallError, Event, Input, Output, Read, Settings, StreamId},
};

/// When the grant of the handshake ends, in milliseconds.
const END: u64 = EXPIRES * 1000;

/// Opens a stream that the agent takes.
#[track_caller]
fn opened(cores: &mut TwoTunnels, mapping: &str) -> StreamId {
    cores.agent.events.clear();
    let stream = cores.client.open(cores.now, mapping).unwrap();
    cores.run();
    let mapping = mapping.into();
    assert_eq!(cores.agent.events, [Event::Opened { stream, mapping }]);
    cores.agent.events.clear();
    stream
}

/// Lets both cores have this time, and answer each other.
fn at(cores: &mut TwoTunnels, now: u64) {
    cores.now = now;
    cores.client.poll(now);
    cores.agent.poll(now);
    cores.run();
}

fn expired(stream: StreamId) -> Event {
    Event::Refused {
        stream,
        reason: Refusal::GrantExpired,
    }
}

/// Two cores whose client holds grants for two mappings, where the one for `db` lasts a
/// minute longer, and a stream to each.
fn two_mappings() -> (TwoTunnels, StreamId, StreamId) {
    let mut cores = TwoTunnels::open(Settings::default());
    let longer = Grant {
        expires: EXPIRES + 60,
        ..cores.grant_for("db")
    };
    cores.further_grant(&broker().sign(&longer)).unwrap();
    cores.run();
    let (web, db) = (opened(&mut cores, "web"), opened(&mut cores, "db"));
    cores.client.events.clear();
    (cores, web, db)
}

#[test]
fn the_agent_closes_a_mappings_streams_when_its_grant_runs_out_and_no_others() {
    let (mut cores, web, db) = two_mappings();
    let another = opened(&mut cores, "web");
    // The client does nothing from here on, and nothing comes in.
    cores.agent.poll(END - 1);
    assert_eq!(cores.agent.events, []);

    cores.agent.poll(END);

    assert_eq!(cores.agent.events, [expired(web), expired(another)]);
    for stream in [web, another] {
        let write = cores.agent.write(END, stream, b"more");
        assert_eq!(write, Err(CallError::NoStream));
    }
    cores.now = END;
    cores.client.poll(END);
    cores.client.events.clear();
    cores.run();
    assert_eq!(cores.client.events, [expired(web), expired(another)]);
    let write = cores.client.write(END, web, b"more");
    assert_eq!(write, Err(CallError::NoStream));

    cores.write_to(End::Client, db, b"to the db");
    cores.write_to(End::Agent, db, b"from the db");
    cores.run();
    assert_eq!(cores.agent.read[&db], b"to the db");
    assert_eq!(cores.client.read[&db], b"from the db");
    cores.agent.poll(END + 60_000);
    assert_eq!(cores.agent.events[2..], [expired(db)]);
}

/// A client that speaks the channel by hand, with a grant for `web` and a stream to it.
fn raw_client() -> (RawChannel, StreamId, StreamId) {
    let mut raw = RawChannel::client(&broker().sign(&raw_grant()));
    let reserved = raw.mux.open().unwrap();
    raw.run();
    raw.read(reserved);
    let stream = raw.mux.open().unwrap();
    raw.write(stream, b"\x03web");
    raw.core.events.clear();
    (raw, reserved, stream)
}

/// What the agent says of a stream whose grant ran out, as the client reads it.
fn refused(stream: u8) -> Vec<u8> {
    let reason = b"\"grant_expired\"";
    let body = [&[0, 0, 0, stream][..], reason].concat();
    let length = u8::try_from(body.len()).unwrap();
    [&[4, 0, length][..], &body].concat()
}

#[test]
fn a_client_that_goes_on_all_the_same_gets_and_gives_nothing_more_of_a_stream_that_was_closed() {
    let (mut raw, reserved, stream) = raw_client();
    // A window of it goes out, and the rest waits for the client to read.
    let bytes = payload(64 * 1024);
    let mut taken = 0;
    for _ in 0..8 {
        taken += raw.core.write(raw.now, stream, &bytes).unwrap();
        raw.run();
    }
    assert_eq!(taken, (256 + 64) * 1024);
    raw.core.finish(raw.now, stream).unwrap();
    raw.core.held.insert(stream);
    raw.write(stream, b"not read yet");

    raw.now = END;
    raw.core.poll(END);
    assert_eq!(raw.read(stream).len(), 256 * 1024);
    raw.run();
    raw.write(stream, b"too late");

    assert_eq!(raw.read(reserved), refused(3));
    assert_eq!(raw.read(stream).len(), 0);
    // It is not told that this was all.
    let end = raw.mux.read(stream, &mut [0]);
    assert_eq!(end, Ok(Read::Waiting));
    raw.core.read(END, stream);
    assert_eq!(raw.core.read.get(&stream), None);
    assert_eq!(raw.core.ended.len(), 0);
}

#[test]
fn a_stream_that_the_client_is_done_with_leaves_its_place_when_its_grant_runs_out() {
    // Its end came in before, and after.
    for before in [true, false] {
        let (mut raw, _, stream) = raw_client();
        raw.core.held.insert(stream);
        raw.core.finish(raw.now, stream).unwrap();
        raw.run();
        if before {
            raw.mux.finish(stream).unwrap();
            raw.run();
        }
        raw.now = END;
        raw.core.poll(END);
        assert_eq!(raw.core.events, [expired(stream)]);
        if !before {
            raw.mux.finish(stream).unwrap();
        }
        raw.run();
        let mut read = [0; 8];
        while let Ok(Read::Bytes(_)) = raw.mux.read(stream, &mut read) {}

        // The agent has no stream open now, so it is slower to ping.
        assert_eq!(raw.core.next_call, Some(END + 60_000), "{before}");
    }
}

#[test]
fn a_fresh_grant_for_the_mapping_keeps_its_streams_open_and_nothing_else_does() {
    let (mut cores, web, _) = two_mappings();
    cores.now = END - 1_000;
    let grant = |cores: &TwoTunnels, mapping: &str, expires| {
        broker().sign(&Grant {
            expires,
            ..cores.grant_for(mapping)
        })
    };
    let others = [
        ("web", EXPIRES),
        ("web", EXPIRES - 1),
        ("web", START / 1000),
        ("db", EXPIRES + 7200),
        ("other", EXPIRES + 7200),
    ];
    for (mapping, expires) in others {
        let grant = grant(&cores, mapping, expires);
        cores.further_grant(&grant).unwrap();
        cores.run();
    }
    let mut closed = TwoTunnels::open(Settings::default());
    std::mem::swap(&mut cores, &mut closed);
    closed.agent.events.clear();
    closed.agent.poll(END);
    assert_eq!(closed.agent.events, [expired(web)]);

    // Each in time before the last runs out.
    let web = opened(&mut cores, "web");
    for hour in 1..=3 {
        cores.now = END + (hour - 1) * 3_600_000 - 1;
        cores.agent.poll(cores.now);
        let grant = grant(&cores, "web", EXPIRES + hour * 3600);
        cores.further_grant(&grant).unwrap();
        cores.run();
    }
    cores.now = END + 3 * 3_600_000 - 1;
    cores.agent.poll(cores.now);
    assert_eq!(cores.agent.events, []);
    cores.agent.poll(cores.now + 1);
    assert_eq!(cores.agent.events, [expired(web)]);
}

#[test]
fn a_stream_opens_again_after_a_fresh_grant() {
    let mut cores = TwoTunnels::open(Settings::default());
    opened(&mut cores, "web");
    cores.now = END;
    cores.agent.poll(END);
    cores.run();
    cores.client.events.clear();

    let stream = cores.client.open(cores.now, "web").unwrap();
    cores.run();
    assert_eq!(cores.client.events, [expired(stream)]);

    let fresh = Grant {
        expires: EXPIRES + 60,
        ..cores.grant_for("web")
    };
    cores.further_grant(&broker().sign(&fresh)).unwrap();
    cores.run();
    let stream = opened(&mut cores, "web");
    cores.agent.poll(END + 59_999);
    assert_eq!(cores.agent.events, []);
    cores.agent.poll(END + 60_000);
    assert_eq!(cores.agent.events, [expired(stream)]);
}

#[test]
fn an_agents_clock_that_steps_back_makes_no_grant_last_longer() {
    let mut cores = TwoTunnels::open(Settings::default());
    let stream = opened(&mut cores, "web");
    let half = 30 * 60_000;
    let back = START - 24 * 60 * 60_000;
    for now in [START + half, back, back + half - 1] {
        at(&mut cores, now);
    }
    // The same grant again is no fresh one.
    let same = broker().sign(&cores.grant_for("web"));
    cores.further_grant(&same).unwrap();
    cores.run();
    assert_eq!(cores.agent.events, []);
    assert_eq!(cores.agent.next_call, Some(back + half));

    at(&mut cores, back + half);
    assert_eq!(cores.agent.events, [expired(stream)]);
    cores.client.events.clear();
    cores.further_grant(&same).unwrap();
    cores.run();
    let refused = Event::GrantRefused {
        mapping: "web".into(),
        reason: Refusal::GrantExpired,
    };
    assert_eq!(cores.client.events, [refused]);
    let stream = cores.client.open(cores.now, "web").unwrap();
    cores.run();
    assert_eq!(cores.client.events[1..], [expired(stream)]);
}

#[test]
fn an_agent_asks_to_be_called_when_a_grant_runs_out() {
    let (mut cores, _, _) = two_mappings();
    cores.agent.poll(END - 1);
    assert_eq!(cores.agent.next_call, Some(END));
    cores.agent.poll(END);
    // For what it sent, and not for the grant that is over.
    assert!(cores.agent.next_call > Some(END));
}

const MINUTE: u64 = 60_000;

fn needed(mapping: &str) -> Event {
    let mapping = mapping.into();
    Event::GrantNeeded { mapping }
}

/// Lets time pass up to this one, and calls each core when it wants to be.
fn pass(cores: &mut TwoTunnels, until: u64) {
    for _ in 0..100_000 {
        let calls = [&cores.client, &cores.agent].map(|core| core.next_call);
        let next = calls.into_iter().flatten().min().unwrap_or(until);
        let next = next.clamp(cores.now, until);
        at(cores, next);
        if next == until {
            return;
        }
    }
    panic!("it goes on and on");
}

/// The client's driver has the broker's fresh grant for a mapping, which holds for an
/// hour, and hands it over.
fn renew(cores: &mut TwoTunnels, mapping: &str) {
    let fresh = Grant {
        expires: cores.now / 1000 + 3600,
        ..cores.grant_for(mapping)
    };
    cores.further_grant(&broker().sign(&fresh)).unwrap();
    cores.run();
}

#[test]
fn a_client_asks_for_a_fresh_grant_before_the_last_runs_out_while_a_stream_uses_it() {
    let mut cores = TwoTunnels::open(Settings::default());
    let stream = opened(&mut cores, "web");
    for _ in 0..5 {
        let began = cores.now;
        pass(&mut cores, began + 30 * MINUTE - 1);
        assert_eq!(cores.client.events, []);
        pass(&mut cores, began + 30 * MINUTE);
        assert_eq!(cores.client.events, [needed("web")]);

        cores.client.events.clear();
        renew(&mut cores, "web");
        let mapping = "web".into();
        assert_eq!(cores.client.events, [Event::Granted { mapping }]);
        cores.client.events.clear();
    }
    assert!(cores.now > END + 60 * MINUTE);
    cores.write_to(End::Client, stream, b"still there");
    cores.run();
    assert_eq!(cores.agent.read[&stream], b"still there");
    assert_eq!(cores.agent.events, []);
}

#[test]
fn nothing_is_renewed_while_no_stream_is_open_to_the_mapping() {
    let mut cores = TwoTunnels::open(Settings::default());
    // Streams to another mapping are none to this one.
    let longer = Grant {
        expires: EXPIRES + 100 * 3600,
        ..cores.grant_for("db")
    };
    cores.further_grant(&broker().sign(&longer)).unwrap();
    cores.run();
    opened(&mut cores, "db");
    let stream = opened(&mut cores, "web");
    pass(&mut cores, START + 20 * MINUTE);
    cores.client.reset(cores.now, stream);
    cores.run();
    cores.client.events.clear();
    cores.agent.events.clear();

    pass(&mut cores, END + 600 * MINUTE);

    assert_eq!(
        (&cores.client.events[..], &cores.agent.events[..]),
        (&[][..], &[][..])
    );
    // The next stream needs a fresh grant first.
    assert!(!cores.client.tunnel.holds_grant(time(cores.now), "web"));
    renew(&mut cores, "web");
    opened(&mut cores, "web");
    let began = cores.now;
    cores.client.events.clear();
    pass(&mut cores, began + 30 * MINUTE);
    assert_eq!(cores.client.events, [needed("web")]);
}

#[test]
fn an_idle_client_asks_for_nothing_and_a_stream_that_comes_late_asks_at_once() {
    let mut cores = TwoTunnels::open(Settings::default());
    pass(&mut cores, END - MINUTE);
    assert_eq!(cores.client.events, []);

    let stream = opened(&mut cores, "web");
    assert_eq!(cores.client.events, [needed("web")]);

    renew(&mut cores, "web");
    pass(&mut cores, END + 20 * MINUTE);
    assert_eq!(cores.agent.events, []);
    cores.write_to(End::Client, stream, b"still there");
    cores.run();
    assert_eq!(cores.agent.read[&stream], b"still there");
}

#[test]
fn a_client_asks_again_while_no_fresh_grant_comes_and_not_after_the_streams_are_closed() {
    let mut cores = TwoTunnels::open(Settings::default());
    let stream = opened(&mut cores, "web");
    let mut asked = Vec::new();
    while cores.now < END {
        let next = cores.now + 1_000;
        pass(&mut cores, next);
        let events = std::mem::take(&mut cores.client.events);
        asked.extend(events.iter().map(|_| (END - cores.now) / 1_000));
        if cores.now < END {
            assert!(events.iter().all(|it| *it == needed("web")), "{events:?}");
        }
    }
    // The seconds that the grant had left, of which half go by. The last is the stream's
    // end.
    assert_eq!(asked, [1800, 900, 450, 225, 112, 56, 28, 14, 7, 3, 1, 0]);
    assert_eq!(cores.agent.events, [expired(stream)]);

    pass(&mut cores, END + 600 * MINUTE);
    assert_eq!(cores.client.events, []);
}

#[test]
fn a_client_that_waits_for_the_agents_answer_asks_for_no_other_grant() {
    let mut cores = TwoTunnels::open(Settings::default());
    opened(&mut cores, "web");
    pass(&mut cores, START + 30 * MINUTE);
    cores.client.events.clear();
    let unknown = Broker::new("key-2", 2);
    let fresh = Grant {
        expires: EXPIRES + 3600,
        ..cores.grant_for("web")
    };
    cores.further_grant(&unknown.sign(&fresh)).unwrap();
    cores.run();
    assert_eq!(cores.agent.events, [Event::GrantKeysNeeded]);
    cores.agent.events.clear();
    // Its agent has the time that it has for the key, and the clock is the client's.
    let client = &mut cores.client;
    for second in 0..29 * 60 {
        client.poll(START + 30 * MINUTE + second * 1_000);
    }
    let renewals = client.events.iter().filter(|it| **it == needed("web"));
    assert_eq!(renewals.count(), 0);
}

/// Moves messages between two cores whose clocks differ.
fn exchange(cores: &mut TwoTunnels, client: u64, agent: u64) {
    cores.client.poll(client);
    cores.agent.poll(agent);
    for _ in 0..1_000 {
        let from_client = std::mem::take(&mut cores.client.outgoing);
        let from_agent = std::mem::take(&mut cores.agent.outgoing);
        if from_client.is_empty() && from_agent.is_empty() {
            return;
        }
        for message in from_client {
            cores.agent.handle(agent, Input::Message(message));
        }
        for message in from_agent {
            cores.client.handle(client, Input::Message(message));
        }
    }
    panic!("the cores never stop");
}

#[test]
fn a_client_whose_clock_is_wrong_does_not_ask_over_and_over() {
    // Two hours ahead, where a fresh grant looks as if it ran out, and a day behind.
    for (ahead, count) in [(2 * 3600, 30), (-24 * 3600, 0)] {
        let wrong = |now: u64| now.saturating_add_signed(ahead * 1_000);
        let mut cores = TwoTunnels::new(Settings::default());
        cores.now = wrong(START);
        cores.grant();
        let token = "token";
        cores.agent.handle(START, Input::Connected { token });
        cores.client.handle(cores.now, Input::Connected { token });
        exchange(&mut cores, wrong(START), START);
        assert!(matches!(cores.client.events[..], [Event::Open { .. }]));
        cores.client.events.clear();
        let stream = cores.client.open(wrong(START), "web").unwrap();

        let mut asked = 0;
        for now in (1..=300).map(|second| START + second * 1_000) {
            exchange(&mut cores, wrong(now), now);
            for event in std::mem::take(&mut cores.client.events) {
                assert_eq!(event, needed("web"));
                asked += 1;
                let fresh = Grant {
                    expires: now / 1000 + 3600,
                    ..cores.grant_for("web")
                };
                let fresh = broker().sign(&fresh);
                cores.client.further_grant(wrong(now), &fresh).unwrap();
                exchange(&mut cores, wrong(now), now);
                let mapping = "web".into();
                assert_eq!(cores.client.events, [Event::Granted { mapping }]);
                // One for another mapping changes nothing about it.
                let other = broker().sign(&cores.grant_for("db"));
                cores.client.further_grant(wrong(now), &other).unwrap();
                exchange(&mut cores, wrong(now), now);
                cores.client.events.clear();
            }
        }

        assert_eq!(asked, count, "{ahead}");
        // It is the agent's clock that counts.
        cores.client.write(wrong(START), stream, b"hello").unwrap();
        exchange(&mut cores, wrong(START) + 300_000, START + 300_000);
        assert_eq!(cores.agent.read[&stream], b"hello");
    }
}

#[test]
fn a_client_that_is_told_its_grant_ran_out_no_longer_takes_it_that_the_agent_holds_one() {
    let mut cores = TwoTunnels::open(Settings::default());
    // The agent's clock is a minute ahead of the client's.
    let now = END - MINUTE;
    let held = |cores: &mut TwoTunnels| cores.client.tunnel.holds_grant(time(now), "web");
    exchange(&mut cores, now, END);
    assert!(held(&mut cores));

    let stream = cores.client.open(now, "web").unwrap();
    exchange(&mut cores, now, END);

    assert!(cores.client.events.contains(&expired(stream)));
    assert!(!held(&mut cores));
}

#[test]
fn an_agents_driver_learns_of_a_closed_stream_ahead_of_what_there_is_to_send() {
    let mut cores = TwoTunnels::open(Settings::default());
    let stream = opened(&mut cores, "web");
    let sent = cores.agent.tunnel.write(time(END - 1), stream, b"to send");
    assert_eq!(sent, Ok(7));

    let first = cores.agent.tunnel.poll(time(END));

    assert_eq!(first, Output::Event(expired(stream)));
    assert!(matches!(
        cores.agent.tunnel.poll(time(END)),
        Output::Send(_)
    ));
}
