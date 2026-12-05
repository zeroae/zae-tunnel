//! What a tunnel's cores do when a session is quiet, when a connection is dead, and
//! when the session is gone.

mod two_cores;

use std::{collections::BTreeMap, mem, time::Duration};

use bytes::Bytes;
use two_cores::{
    End, forge, payload, read, stream, time,
    tunnel::{Core, START, STREAM_WINDOW, TwoTunnels},
};
use zae_tunnel_core::{
    Backoff,
    grant::Refusal,
    session,
    tunnel::{CallError, Error, Event, Input, Settings, StreamId},
};

const ENDS: [End; 2] = [End::Client, End::Agent];

const MINUTE: u64 = 60_000;

/// When the grants of the streams here end, in Unix seconds: in a year, which no test
/// comes near.
const LASTING: u64 = START / 1000 + 365 * 24 * 3600;

/// Two cores whose channel is open, with a stream to a mapping.
fn with_stream(settings: Settings) -> (TwoTunnels, StreamId) {
    with_stream_until(LASTING, settings)
}

fn with_stream_until(expires: u64, settings: Settings) -> (TwoTunnels, StreamId) {
    let mut cores = TwoTunnels::open_until(expires, settings);
    let stream = cores.client.open(cores.now, "web").unwrap();
    cores.run();
    for end in ENDS {
        cores.core(end).events.clear();
    }
    (cores, stream)
}

/// Lets time pass, and calls both cores at the end of it.
fn wait(cores: &mut TwoTunnels, millis: u64) {
    cores.now += millis;
    for end in ENDS {
        let now = cores.now;
        cores.core(end).poll(now);
    }
}

/// When a core wants to be called, but for its grant.
fn called(core: &Core) -> Option<u64> {
    core.next_call
        .filter(|at| *at < START + 30 * 24 * 60 * MINUTE)
}

/// How many messages of its stream a core sent.
fn sent(core: &Core) -> usize {
    stream(&core.outgoing).len()
}

/// Fails unless each core pings after so many milliseconds of quiet, and not
/// sooner, and again after as many.
#[track_caller]
fn assert_pings_after(cores: &mut TwoTunnels, quiet: u64) {
    for _ in 0..3 {
        for end in ENDS {
            let next_call = Some(cores.now + quiet);
            assert_eq!(cores.core(end).next_call, next_call, "{end:?}");
        }
        wait(cores, quiet - 1);
        for end in ENDS {
            assert_eq!(sent(cores.core(end)), 0, "{end:?}");
        }
        wait(cores, 1);
        for end in ENDS {
            assert_eq!(sent(cores.core(end)), 1, "{end:?}");
        }
        cores.run();
        for end in ENDS {
            assert_eq!(cores.core(end).events, [], "{end:?}");
        }
    }
}

#[test]
fn a_core_pings_after_60_seconds_of_quiet_while_no_stream_is_open() {
    assert_pings_after(&mut TwoTunnels::open(Settings::default()), 60_000);
}

#[test]
fn a_core_pings_after_15_seconds_of_quiet_while_a_stream_is_open() {
    let (mut cores, stream) = with_stream(Settings::default());
    assert_pings_after(&mut cores, 15_000);

    cores.client.reset(cores.now, stream);
    cores.run();
    cores.agent.events.clear();
    assert_pings_after(&mut cores, 60_000);
}

#[test]
fn the_times_of_quiet_are_settings() {
    let settings = Settings {
        ping_in_use: Duration::from_secs(3),
        ping_idle: Duration::from_secs(7),
        ..Settings::default()
    };
    assert_pings_after(&mut TwoTunnels::open(settings.clone()), 7_000);
    assert_pings_after(&mut with_stream(settings).0, 3_000);
}

/// It is the other end that is not heard: what this end sends makes nothing quiet.
#[test]
fn a_core_that_hears_the_other_end_does_not_ping() {
    for (end, other) in [(End::Client, End::Agent), (End::Agent, End::Client)] {
        let (mut cores, stream) = with_stream(Settings::default());
        for _ in 0..10 {
            wait(&mut cores, 14_000);
            assert_eq!((sent(&cores.client), sent(&cores.agent)), (0, 0));
            cores.write_to(other, stream, b"still there");
            cores.run();
            assert_eq!(sent(cores.core(end)), 0);
        }
    }
}

#[test]
fn a_ping_that_is_not_answered_in_5_seconds_is_a_dead_connection() {
    for end in ENDS {
        let (mut cores, _) = with_stream(Settings::default());
        wait(&mut cores, 15_000);
        let core = cores.core(end);
        let now = core.next_call.unwrap() - 500;
        for _ in 0..9 {
            core.poll(core.next_call.unwrap());
        }
        core.poll(now + 4_999);
        assert_eq!(core.events, []);
        core.poll(now + 5_000);
        assert_eq!(core.events, [Event::Reconnect]);
        assert_eq!(called(core), None);
    }
}

/// A machine that slept: its core is called once, a long time after it asked to be.
#[test]
fn a_call_that_comes_late_makes_one_ping() {
    for end in ENDS {
        let (mut cores, _) = with_stream(Settings::default());
        wait(&mut cores, 10 * MINUTE);
        assert_eq!(sent(cores.core(end)), 1);
        let now = cores.now;
        assert_eq!(cores.core(end).next_call, Some(now + 500));
        cores.run();
        assert_eq!(cores.core(end).events, []);
        assert_eq!(cores.core(end).next_call, Some(now + 15_000));
    }
}

/// Two cores with their drivers, over a service whose connections a test cuts. A
/// message takes 10 ms, and a driver reconnects at once where it can.
struct Network {
    cores: TwoTunnels,
    /// Whether an end's connection is cut, so that nothing comes or goes over it and
    /// nobody says so, and whether no other can be opened.
    cut: [bool; 2],
    /// What is on its way, by the time it arrives.
    way: BTreeMap<(u64, usize), (End, Bytes)>,
    count: usize,
    /// When each end's driver was asked to reconnect.
    asked: [Vec<u64>; 2],
}

impl Network {
    fn new(cores: TwoTunnels) -> Network {
        Network {
            cores,
            cut: [false; 2],
            way: BTreeMap::new(),
            count: 0,
            asked: [Vec::new(), Vec::new()],
        }
    }

    /// What the drivers do with what came out.
    fn drive(&mut self) {
        for (end, to) in [(End::Client, End::Agent), (End::Agent, End::Client)] {
            let now = self.cores.now;
            let core = self.cores.core(end);
            let messages = mem::take(&mut core.outgoing);
            let reconnect = core.events.iter().position(|it| *it == Event::Reconnect);
            if let Some(at) = reconnect {
                core.events.remove(at);
                self.asked[end as usize].push(now);
                self.way.retain(|_, (to, _)| *to != end);
                core.handle(
                    now,
                    match self.cut[end as usize] {
                        true => Input::Disconnected,
                        false => Input::Connected { token: "token" },
                    },
                );
            }
            // AWS's handshake is not made again, on any connection.
            let mut carried = stream(&messages).into_iter();
            assert!(carried.all(|message| message.payload_type == 1));
            for message in messages {
                self.count += 1;
                if !self.cut[end as usize] {
                    let arrival = (now + 10, self.count);
                    self.way.insert(arrival, (to, message));
                }
            }
        }
    }

    /// Lets time pass, and calls each core when it wants to be.
    fn run(&mut self, millis: u64) {
        let until = self.cores.now + millis;
        for _ in 0..20_000 {
            self.drive();
            let calls = ENDS.map(|end| self.cores.core(end).next_call);
            let arrival = self.way.keys().next().map(|(at, _)| *at);
            let next = calls.into_iter().chain([arrival]).flatten().min();
            let next = next.unwrap_or(until).clamp(self.cores.now, until);
            let left = next == until && arrival.is_none_or(|at| at > until);
            let passed = next - self.cores.now;
            wait(&mut self.cores, passed);
            while let Some(entry) = self.way.first_entry()
                && entry.key().0 <= self.cores.now
            {
                let (to, message) = entry.remove();
                if !self.cut[to as usize] {
                    let now = self.cores.now;
                    self.cores.core(to).handle(now, Input::Message(message));
                }
            }
            if left
                && ENDS
                    .iter()
                    .all(|end| self.cores.core(*end).outgoing.is_empty())
            {
                return;
            }
        }
        panic!("it goes on and on");
    }

    fn cut(&mut self, end: End) {
        self.cut[end as usize] = true;
        self.way.clear();
    }

    fn mend(&mut self, end: End) {
        self.cut[end as usize] = false;
    }
}

#[test]
fn a_transfer_that_is_cut_for_60_seconds_completes_after_a_resume() {
    for cut in [&[End::Client][..], &[End::Agent], &ENDS] {
        let (cores, stream) = with_stream(Settings::default());
        let mut network = Network::new(cores);
        let bytes = [payload(3 << 18), payload(1 << 19)];
        let mut written = [0; 2];
        let began = network.cores.now;
        let (mut cut_at, mut done) = (None, false);
        for _ in 0..20_000 {
            let now = network.cores.now;
            for end in ENDS {
                let rest = &bytes[end as usize][written[end as usize]..];
                let taken = network.cores.core(end).write(now, stream, rest).unwrap();
                written[end as usize] += taken;
            }
            network.run(10);
            let read = |core: &Core| core.read.get(&stream).map_or(0, Vec::len);
            if cut_at.is_none() && read(&network.cores.agent) > 1 << 17 {
                cut_at = Some(network.cores.now);
                cut.iter().for_each(|end| network.cut(*end));
            }
            if cut_at.is_some_and(|at| network.cores.now >= at + MINUTE) {
                cut.iter().for_each(|end| network.mend(*end));
            }
            done = read(&network.cores.agent) == bytes[0].len()
                && read(&network.cores.client) == bytes[1].len();
            if done {
                break;
            }
        }

        assert!(done, "it took more than {} ms", network.cores.now - began);
        assert!(network.cores.agent.read[&stream] == bytes[0]);
        assert!(network.cores.client.read[&stream] == bytes[1]);
        for end in ENDS {
            let core = network.cores.core(end);
            // The channel opens once, so a second handshake would show here.
            assert!(
                core.events
                    .iter()
                    .all(|it| matches!(it, Event::Writable(_))),
                "{:?}",
                core.events
            );
            let asked = network.asked[end as usize].len();
            assert!(asked > 0 || !cut.contains(&end), "{end:?}");
        }
        // The first is asked for in 5 seconds, and the cut is over before the last.
        let asked = &network.asked[cut[0] as usize];
        let after: Vec<_> = asked.iter().map(|at| at - cut_at.unwrap()).collect();
        assert!(after[0] <= 5_500 && after.len() <= 8, "{after:?}");
    }
}

/// Two cores whose client went away, with bytes of both ends' on their way, and how
/// much the agent's app could write by now.
fn without_client() -> (TwoTunnels, StreamId) {
    let (mut cores, stream) = with_stream(Settings::default());
    cores.write_to(End::Client, stream, b"asked, ");
    cores.run();
    cores.write_to(End::Agent, stream, b"answered");
    let now = cores.now;
    cores.agent.outgoing.clear();
    cores.client.handle(now, Input::Disconnected);
    cores.client.events.clear();
    (cores, stream)
}

/// What the agent's core asks of its driver in an hour.
fn an_hour_alone(cores: &mut TwoTunnels) -> (usize, usize) {
    alone(cores, 60 * MINUTE)
}

/// What the agent's core asks of its driver in some time, with each call when it asks
/// for one: how many messages it sends, and how often it is to reconnect, which its
/// driver does.
fn alone(cores: &mut TwoTunnels, millis: u64) -> (usize, usize) {
    let until = cores.now + millis;
    let (mut sent, mut asked) = (0, 0);
    for _ in 0..100_000 {
        let now = cores.now;
        let core = &mut cores.agent;
        sent += mem::take(&mut core.outgoing).len();
        if core.events.contains(&Event::Reconnect) {
            core.events.clear();
            asked += 1;
            core.handle(now, Input::Connected { token: "token" });
        }
        let next = core.next_call.unwrap_or(until).min(until);
        cores.now = next;
        if next == until {
            return (sent, asked);
        }
        core.poll(next);
    }
    panic!("it goes on and on");
}

/// The client comes back, and what both ends wrote comes out.
fn client_comes_back(cores: &mut TwoTunnels, stream: StreamId) {
    let now = cores.now;
    cores
        .client
        .handle(now, Input::Connected { token: "token" });
    cores.run();
    for _ in 0..4 {
        wait(cores, 500);
        cores.run();
    }
    assert_eq!(cores.client.read[&stream], b"answered");
    cores.write_to(End::Client, stream, b"and asked again");
    cores.run();
    assert_eq!(cores.agent.read[&stream], b"asked, and asked again");
    assert_eq!(
        (&cores.client.events[..], &cores.agent.events[..]),
        (&[][..], &[][..])
    );
}

#[test]
fn an_agent_that_the_service_pauses_sends_nothing_and_keeps_its_streams() {
    let (mut cores, stream) = without_client();
    let (_, like) = cores.sent.last().unwrap();
    let pause = service(like, "pause_publication");
    cores.agent.handle(cores.now, Input::Message(pause));

    assert_eq!(an_hour_alone(&mut cores), (0, 0));
    assert_eq!(called(&cores.agent), None);
    client_comes_back(&mut cores, stream);
}

/// Its own connection may be the dead one, so it tries another. If that is as quiet,
/// it takes it that the client is away, whether or not the service says so: what
/// it would send only keeps AWS from ending the session.
#[test]
fn an_agent_that_is_not_answered_on_two_connections_sends_nothing_and_keeps_its_streams() {
    let (mut cores, stream) = without_client();

    let (count, asked) = an_hour_alone(&mut cores);
    // Every 500 ms for 5 seconds, twice.
    assert!((1..=21).contains(&count), "{count} messages");
    assert_eq!(asked, 1);
    assert_eq!(called(&cores.agent), None);
    assert_eq!(an_hour_alone(&mut cores), (0, 0));
    client_comes_back(&mut cores, stream);
}

/// Its grant runs out meanwhile, and that the streams are closed waits for the client.
#[test]
fn an_agent_without_a_client_closes_the_streams_of_a_grant_that_runs_out_and_sends_nothing() {
    for paused in [false, true] {
        let (mut cores, stream) = with_stream_until(START / 1000 + 600, Settings::default());
        let now = cores.now;
        cores.client.handle(now, Input::Disconnected);
        cores.client.events.clear();
        cores.write_to(End::Agent, stream, b"nobody is there");
        if paused {
            let pause = service(&cores.sent.last().unwrap().1, "pause_publication");
            cores.agent.handle(now, Input::Message(pause));
        }
        alone(&mut cores, 9 * MINUTE);
        assert_eq!(cores.agent.events, []);

        assert_eq!(alone(&mut cores, 60 * MINUTE), (0, 0));

        let reason = Refusal::GrantExpired;
        assert_eq!(cores.agent.events, [Event::Refused { stream, reason }]);
        assert_eq!(cores.agent.next_call, None);
    }
}

/// The same, where nothing waits for an answer.
#[test]
fn an_idle_agent_without_a_client_pings_on_two_connections_and_then_sends_nothing() {
    let (mut cores, _) = with_stream(Settings::default());
    let now = cores.now;
    cores.client.handle(now, Input::Disconnected);
    cores.client.events.clear();

    let (count, asked) = an_hour_alone(&mut cores);
    assert!((2..=21).contains(&count), "{count} messages");
    assert_eq!(asked, 1);
    assert_eq!(an_hour_alone(&mut cores), (0, 0));

    // A client that is back says so, though it has nothing to send.
    let now = cores.now;
    cores
        .client
        .handle(now, Input::Connected { token: "token" });
    assert!(sent(&cores.client) > 0);
    cores.run();
    assert_eq!(cores.agent.next_call, Some(cores.now + 15_000));
}

/// A message of AWS's service, which has no payload. Any message does for the rest
/// of its header.
fn service(like: &Bytes, kind: &str) -> Bytes {
    let mut message = forge(like, 0, b"").to_vec();
    message[4..36].copy_from_slice(format!("{kind:32}").as_bytes());
    message[112..116].fill(0);
    message.into()
}

#[test]
fn every_stream_ends_when_the_session_is_gone() {
    for end in ENDS {
        for closed_by_service in [false, true] {
            let (mut cores, first) = with_stream(Settings::default());
            let others = [(); 2].map(|()| cores.client.open(cores.now, "web").unwrap());
            let over = cores.client.open(cores.now, "web").unwrap();
            cores.run();
            cores.client.reset(cores.now, over);
            cores.run();
            for end in ENDS {
                cores.core(end).held.insert(first);
            }
            cores.write_to(End::Client, first, b"last");
            cores.write_to(End::Agent, first, b"last");
            cores.run();
            cores.core(end).events.clear();

            let now = cores.now;
            let closed = service(&cores.sent.last().unwrap().1, "channel_closed");
            let core = cores.core(end);
            core.handle(
                now,
                match closed_by_service {
                    true => Input::Message(closed),
                    false => Input::Lost,
                },
            );

            let streams = [first, others[0], others[1]];
            let (ended, lost) = core.events.split_last().unwrap();
            assert_eq!(lost, streams.map(Event::SessionLost));
            assert!(
                matches!(ended, Event::Ended(Error::Session(_))),
                "{ended:?}"
            );
            assert_eq!((core.outgoing.len(), core.next_call), (0, None));
            // What came in before can still be read, and nothing can be written.
            assert_eq!(core.write(now, first, b"more"), Err(CallError::NoChannel));
            core.read(now, first);
            assert_eq!(core.read[&first], b"last");
        }
    }
}

/// The driver says so whenever it finds out: with a connection, without one, and
/// before the channel was open.
#[test]
fn a_session_that_is_gone_is_over_whatever_it_was_doing() {
    let lost = Event::Ended(Error::Session(session::Error::Lost));
    for end in ENDS {
        for down in [false, true] {
            let mut cores = TwoTunnels::open(Settings::default());
            let core = cores.core(end);
            if down {
                core.handle(START, Input::Disconnected);
                core.handle(START, Input::Disconnected);
                core.events.clear();
            }
            core.handle(START, Input::Lost);
            assert_eq!(core.events, std::slice::from_ref(&lost));
            core.handle(START, Input::Disconnected);
            core.handle(START, Input::Connected { token: "token" });
            core.poll(START + 60 * MINUTE);
            assert_eq!(core.events, std::slice::from_ref(&lost));
            assert_eq!((core.outgoing.len(), core.next_call), (0, None));
        }
        let mut cores = TwoTunnels::new(Settings::default());
        cores.grant();
        cores.core(end).handle(START, Input::Lost);
        assert_eq!(cores.core(end).events, std::slice::from_ref(&lost));
    }
}

#[test]
fn a_client_that_slept_for_ten_minutes_goes_on_with_its_streams() {
    let (mut cores, stream) = with_stream(Settings::default());
    cores.write_to(End::Client, stream, b"before, ");
    cores.run();
    alone(&mut cores, 10 * MINUTE);
    cores.agent.events.clear();

    // It wakes, and nobody has told it that its connection is dead.
    cores.client.poll(cores.now);
    assert_eq!(sent(&cores.client), 1);
    cores.write_to(End::Client, stream, b"and after");
    let mut network = Network::new(cores);
    network.cut(End::Client);
    network.run(5_001);
    assert_eq!(network.asked[End::Client as usize].len(), 1);
    network.mend(End::Client);
    network.run(2_000);

    let now = network.cores.now;
    let cores = &mut network.cores;
    assert_eq!(cores.agent.read[&stream], b"before, and after");
    cores.agent.write(now, stream, b"answered").unwrap();
    network.run(100);
    let cores = &network.cores;
    assert_eq!(cores.client.read[&stream], b"answered");
    let events = [&cores.client.events[..], &cores.agent.events[..]];
    assert_eq!(events, [&[][..], &[]]);
}

/// How long a client may be suspended and keep its session, as #76 and decision 45 of
/// #51 promise: less than this.
const SUSPENSION: u64 = 20 * MINUTE;

/// What a client needs to have another connection once it finds its own dead, when AWS
/// lets two attempts fail: three attempts, each of which the native driver gives 15
/// seconds for the broker's resume call and a WebSocket to AWS (`OPENING` in
/// `crates/zae-tunnel-native/src/connection.rs`), with the core's waits of 1 and then 2
/// seconds between them (`crates/zae-tunnel-core/src/backoff.rs`).
const RESUME_NEEDS: u64 = 3 * 15_000 + 1_000 + 2_000;

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap()
}

/// What settings leave a client to resume in, at the worst moment: `away`, less the
/// suspension, the quiet before a ping of a session with no stream open, and the time a
/// ping waits for its answer. Decision 45 of #51 calls it the resume.
fn resuming(settings: &Settings) -> Option<u64> {
    let answer = settings.session.answer_timeout?;
    millis(settings.away)
        .checked_sub(SUSPENSION)?
        .checked_sub(millis(settings.ping_idle))?
        .checked_sub(millis(answer))
}

/// With the default settings, a client suspended for just under what it is promised, at
/// the worst moment, comes back to its session, with or without a stream open. The worst
/// moment is the last before a ping, when the agent has not heard the client for the
/// longest. Neither core ends the session: its driver does when [`Tunnel::is_away`] says
/// so, so that is what is asked of each core when its driver would ask it.
#[test]
fn a_client_suspended_for_just_under_20_minutes_keeps_its_session() {
    let settings = Settings::default();
    let resuming = resuming(&settings).unwrap_or(0);
    assert!(resuming >= RESUME_NEEDS, "{resuming} ms to resume in");
    for open in [true, false] {
        let (mut cores, stream, quiet) = match open {
            true => {
                let (cores, stream) = with_stream(settings.clone());
                (cores, Some(stream), settings.ping_in_use)
            }
            false => (TwoTunnels::open(settings.clone()), None, settings.ping_idle),
        };
        wait(&mut cores, millis(quiet) - 1);
        for end in ENDS {
            assert_eq!(sent(cores.core(end)), 0, "{end:?}");
        }
        alone(&mut cores, SUSPENSION - 1);
        cores.agent.events.clear();

        // It wakes, and its connection is dead: its ping goes nowhere.
        let woke = cores.now;
        cores.client.poll(woke);
        assert_eq!(sent(&cores.client), 1, "open: {open}");
        cores.client.outgoing.clear();
        while !cores.client.events.contains(&Event::Reconnect) {
            let next = cores.client.next_call.unwrap();
            assert!(next <= woke + 5_000, "open: {open}");
            cores.now = next;
            cores.client.poll(next);
        }
        cores.client.events.clear();
        // Its driver asks whether to resume, or to start another session.
        let now = cores.now;
        assert!(!cores.client.tunnel.is_away(time(now)), "open: {open}");

        // The agent does not end the session before the client is back.
        cores.now += resuming;
        let now = cores.now;
        assert!(!cores.agent.tunnel.is_away(time(now)), "open: {open}");
        alone(&mut cores, 0);
        cores
            .client
            .handle(now, Input::Connected { token: "token" });
        let mut network = Network::new(cores);
        network.run(2_000);

        let cores = &mut network.cores;
        let now = cores.now;
        let stream = stream.unwrap_or_else(|| cores.client.open(now, "web").unwrap());
        cores.write_to(End::Client, stream, b"after");
        network.run(1_000);
        let cores = &network.cores;
        assert_eq!(
            cores.agent.read.get(&stream).map(Vec::as_slice),
            Some(&b"after"[..])
        );
        let events = [&cores.client.events[..], &cores.agent.events[..]];
        assert!(
            events
                .iter()
                .flat_map(|it| it.iter())
                .all(|it| matches!(it, Event::Opened { .. })),
            "open: {open}, {events:?}"
        );
    }
}

/// Each end takes the session to be gone once it has not heard the other for `away`, and
/// not before, whether or not its driver called it meanwhile: the agent's waits on
/// nothing once its client is away, and the client's was suspended.
#[test]
fn each_end_takes_the_session_to_be_gone_after_away_and_not_before() {
    let settings = Settings::default();
    let away = millis(settings.away);
    for (unheard, gone) in [(away - 1, false), (away, true)] {
        let mut cores = TwoTunnels::open(settings.clone());
        alone(&mut cores, unheard);
        let now = cores.now;
        for end in ENDS {
            let is_away = cores.core(end).tunnel.is_away(time(now));
            assert_eq!(is_away, gone, "{end:?} after {unheard} ms");
        }
    }
}

#[test]
fn an_agent_without_a_client_takes_a_window_of_a_stream_and_no_more() {
    let (mut cores, stream) = without_client();
    an_hour_alone(&mut cores);
    let bytes = payload(64 * 1024);
    let mut taken = 0;
    for _ in 0..100 {
        taken += cores.agent.write(cores.now, stream, &bytes).unwrap();
    }
    // What yamux lets go ahead of the client, and what waits.
    assert!(taken <= STREAM_WINDOW + 64 * 1024, "{taken} bytes");
    assert_eq!(an_hour_alone(&mut cores), (0, 0));
}

/// A client whose connections open, and on which no agent answers, keeps each for
/// longer: the agent may come back while it has it.
#[test]
fn a_client_that_is_not_answered_tries_connections_after_waits_that_double() {
    let (mut cores, _) = with_stream(Settings::default());
    wait(&mut cores, 15_000);
    for seconds in [
        5,
        5 + 1,
        5 + 2,
        5 + 4,
        5 + 8,
        5 + 16,
        5 + 32,
        5 + 60,
        5 + 60,
    ] {
        let asked = cores.now + seconds * 1000;
        for _ in 0..200 {
            assert_eq!(cores.client.events, []);
            assert!(mem::take(&mut cores.client.outgoing).len() <= 2);
            cores.now = cores.client.next_call.unwrap();
            cores.client.poll(cores.now);
            if cores.now >= asked {
                break;
            }
        }
        assert_eq!(
            (cores.now, mem::take(&mut cores.client.events)),
            (asked, vec![Event::Reconnect])
        );
        cores
            .client
            .handle(asked, Input::Connected { token: "token" });
    }

    // The agent is back, and its first words are enough.
    cores
        .agent
        .handle(cores.now, Input::Connected { token: "token" });
    cores.run();
    wait(&mut cores, 14_999);
    assert_eq!(cores.client.events, []);
    cores.client.handle(cores.now, Input::Disconnected);
    assert_eq!(cores.client.events, [Event::Reconnect]);
}

/// Only the client says that it is back: an agent with nothing to say is quiet on a
/// connection of its own, for there may be no client.
#[test]
fn an_agent_that_connects_again_does_not_ping() {
    let (mut cores, _) = with_stream(Settings::default());
    wait(&mut cores, 14_000);
    cores.agent.handle(cores.now, Input::Disconnected);
    cores.agent.events.clear();
    cores
        .agent
        .handle(cores.now, Input::Connected { token: "token" });
    assert_eq!(sent(&cores.agent), 0);
    assert_eq!(cores.agent.next_call, Some(cores.now + 15_000));
}

/// A driver that starts a session as soon as it may, while each is gone again a
/// second after its channel opened.
#[test]
fn a_driver_is_made_to_wait_twice_as_long_after_each_session_that_is_short_lived() {
    let mut backoff = Backoff::default();
    let mut now = START;
    let mut waits = Vec::new();
    for _ in 0..9 {
        let mut cores = TwoTunnels::new(Settings::default());
        cores.now = now;
        cores.grant();
        cores.connect();
        cores.run();
        let event = &cores.client.events[..];
        assert!(matches!(event, [Event::Open { .. }]), "{event:?}");
        backoff.opened(time(now));

        now += 1000;
        cores.client.handle(now, Input::Lost);
        let event = cores.client.events.last();
        assert_eq!(
            event,
            Some(&Event::Ended(Error::Session(session::Error::Lost)))
        );
        backoff.ended(time(now));

        let next = backoff.next(time(now)).map_or(now, |next| next.get());
        waits.push((next - now) / 1000);
        now = next;
    }
    assert_eq!(waits, [1, 2, 4, 8, 16, 32, 60, 60, 60]);
}

/// A connection that closes says nothing of the client, so the first one that is
/// quiet after it may be dead, and is not the second in a row.
#[test]
fn an_agent_whose_connection_closed_tries_two_that_are_quiet_before_it_stops() {
    let (mut cores, stream) = without_client();
    let now = cores.now;
    cores.agent.handle(now, Input::Disconnected);

    let (_, asked) = an_hour_alone(&mut cores);
    assert_eq!(asked, 2);
    assert_eq!(an_hour_alone(&mut cores), (0, 0));
    client_comes_back(&mut cores, stream);
}

/// A connection after one that closed, on which the agent was heard, has 5 seconds too.
#[test]
fn a_connection_after_one_that_closed_is_dead_when_5_seconds_go_by() {
    for end in ENDS {
        let (mut cores, stream) = with_stream(Settings::default());
        let now = cores.now;
        let core = cores.core(end);
        core.handle(now, Input::Disconnected);
        assert_eq!(core.events, [Event::Reconnect]);
        core.events.clear();
        core.handle(now, Input::Connected { token: "token" });
        core.write(now, stream, b"anyone?").unwrap();
        core.poll(now + 4_999);
        assert_eq!(core.events, []);
        core.poll(now + 5_000);
        assert_eq!(core.events, [Event::Reconnect]);
    }
}

#[test]
fn a_stream_that_was_reset_is_not_lost_with_the_session() {
    let (mut cores, first) = with_stream(Settings::default());
    let others = [(); 8].map(|()| cores.client.open(cores.now, "web").unwrap());
    cores.run();
    let now = cores.now;
    cores.client.handle(now, Input::Disconnected);
    // More than the session has room for, so that a reset does not go out.
    for stream in others {
        for _ in 0..8 {
            let bytes = [0; 64 * 1024];
            cores.client.write(now, stream, &bytes).unwrap();
        }
    }
    cores.client.reset(now, first);
    cores.client.events.clear();

    cores.client.handle(now, Input::Lost);
    let ended = Event::Ended(Error::Session(session::Error::Lost));
    let lost = others.map(Event::SessionLost).into_iter();
    let expected: Vec<_> = lost.chain([ended]).collect();
    assert_eq!(cores.client.events, expected);
}

/// The agent was told to send nothing as the client's connection closed, with its
/// answer to the client's first message on the way.
#[test]
fn a_client_that_connects_again_before_its_channel_is_open_wakes_an_agent_that_stopped() {
    let mut cores = TwoTunnels::new(Settings::default());
    cores.grant();
    cores.connect();
    let mut lost = false;
    cores.run_over(|end, messages| {
        let answer = |message: &Bytes| read(message).payload_type == 1 && end == End::Agent;
        lost |= messages.iter().any(answer);
        messages.into_iter().filter(|it| !answer(it)).collect()
    });
    assert!(lost);
    assert_eq!(cores.client.events, []);
    let now = cores.now;
    cores.client.handle(now, Input::Disconnected);
    let pause = service(&cores.sent.last().unwrap().1, "pause_publication");
    cores.agent.handle(now, Input::Message(pause));
    cores.agent.outgoing.clear();

    let token = "token";
    cores.client.handle(now, Input::Connected { token });
    cores.run();
    wait(&mut cores, 500);
    cores.run();
    for end in ENDS {
        let events = &cores.core(end).events;
        assert!(
            matches!(events.last(), Some(Event::Open { .. })),
            "{events:?}"
        );
    }
}

#[test]
fn how_long_an_end_was_not_heard_is_counted_over_its_connections() {
    let (mut cores, _) = with_stream(Settings::default());
    let unheard = |cores: &mut TwoTunnels, end: End| {
        let now = time(cores.now);
        cores.core(end).tunnel.unheard(now).as_secs()
    };
    for end in ENDS {
        assert_eq!(unheard(&mut cores, end), 0, "{end:?}");
    }

    // Its messages go nowhere, on one connection after the other.
    for _ in 0..4 {
        cores.now += 10_000;
        let now = cores.now;
        cores.client.poll(now);
        cores.client.handle(now, Input::Disconnected);
        cores
            .client
            .handle(now, Input::Connected { token: "token" });
        cores.client.outgoing.clear();
    }
    assert_eq!(unheard(&mut cores, End::Client), 40);

    cores.now += 10_000;
    cores.client.poll(cores.now);
    cores.run();
    assert_eq!(unheard(&mut cores, End::Client), 0);
}
